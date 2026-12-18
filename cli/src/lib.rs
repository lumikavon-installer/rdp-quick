mod platform;

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};
#[cfg(windows)]
use uds_windows::{UnixListener as Listener, UnixStream as Stream};

const MAX_REQUEST: usize = 4096;
const MAX_RESPONSE: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);
const UNAVAILABLE: &str = "RDP Quick is not running or its control endpoint is unavailable";
const PROTOCOL_ERROR: &str = "RDP Quick control request failed";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Show,
    Hide,
    Toggle,
    Status,
    List,
    Connect { id: Option<String> },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    ok: bool,
    value: Value,
}

type Handler = Arc<dyn Fn(Command) -> Result<Value, String> + Send + Sync>;

pub struct ControlServer {
    stopped: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn socket_directory(state_dir: &Path) -> Result<PathBuf, String> {
    let state_dir = state_dir
        .canonicalize()
        .map_err(|_| UNAVAILABLE.to_owned())?;
    let preferred = state_dir.join("control-v1");
    if preferred.join("control.sock").to_string_lossy().len() <= 100 {
        return Ok(preferred);
    }
    let digest = Sha256::digest(state_dir.to_string_lossy().as_bytes());
    let suffix: String = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let directory = std::env::temp_dir()
        .canonicalize()
        .map_err(|_| UNAVAILABLE.to_owned())?
        .join(format!("rdpq-{suffix}"));
    if directory.join("control.sock").to_string_lossy().len() > 100 {
        return Err(UNAVAILABLE.to_owned());
    }
    Ok(directory)
}

/// Start a private local control server. Keep the returned value for the app lifetime.
pub fn start(state_dir: &Path, handler: Handler) -> Result<ControlServer, String> {
    let directory = socket_directory(state_dir)?;
    platform::private_directory(&directory)?;
    let socket = directory.join("control.sock");
    let mut lock = platform::open_lock(&directory.join("instance.lock"))?;
    lock.try_lock_exclusive()
        .map_err(|_| UNAVAILABLE.to_owned())?;
    let mut previous = String::new();
    (&mut lock)
        .take(257)
        .read_to_string(&mut previous)
        .map_err(|_| UNAVAILABLE.to_owned())?;
    if previous.len() > 256 {
        return Err(UNAVAILABLE.to_owned());
    }
    if fs::symlink_metadata(&socket).is_ok() {
        let expected: platform::Identity =
            serde_json::from_str(&previous).map_err(|_| UNAVAILABLE.to_owned())?;
        if platform::identity(&socket)? != expected
            || !matches!(connect(&socket), Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused)
        {
            return Err(UNAVAILABLE.to_owned());
        }
        fs::remove_file(&socket).map_err(|_| UNAVAILABLE.to_owned())?;
    }
    let listener = Listener::bind(&socket).map_err(|_| UNAVAILABLE.to_owned())?;
    let identity = platform::identity(&socket)?;
    let socket_guard = SocketGuard {
        path: socket,
        identity,
    };
    let record = serde_json::to_vec(&socket_guard.identity).map_err(|_| UNAVAILABLE.to_owned())?;
    lock.set_len(0)
        .and_then(|_| lock.seek(SeekFrom::Start(0)))
        .and_then(|_| lock.write_all(&record))
        .and_then(|_| lock.sync_all())
        .map_err(|_| UNAVAILABLE.to_owned())?;
    listener
        .set_nonblocking(true)
        .map_err(|_| UNAVAILABLE.to_owned())?;
    let stopped = Arc::new(AtomicBool::new(false));
    let worker_stopped = stopped.clone();
    let worker = thread::Builder::new()
        .name("rdp-quick-control".into())
        .spawn(move || {
            serve(listener, &worker_stopped, &handler);
            drop(socket_guard);
            drop(lock);
        })
        .map_err(|_| UNAVAILABLE.to_owned())?;
    Ok(ControlServer {
        stopped,
        worker: Some(worker),
    })
}

struct SocketGuard {
    path: PathBuf,
    identity: platform::Identity,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if platform::identity(&self.path).ok().as_ref() == Some(&self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn serve(listener: Listener, stopped: &AtomicBool, handler: &Handler) {
    while !stopped.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                if stream.set_nonblocking(true).is_err() {
                    continue;
                }
                let deadline = Instant::now() + TIMEOUT;
                let result = read_frame(&mut stream, MAX_REQUEST, deadline, stopped)
                    .and_then(|bytes| serde_json::from_slice::<Command>(&bytes).map_err(|_| ()))
                    .and_then(|command| handler(command).map_err(|_| ()));
                let response = match result {
                    Ok(value) => Response { ok: true, value },
                    Err(()) => Response {
                        ok: false,
                        value: Value::Null,
                    },
                };
                if let Ok(bytes) = serde_json::to_vec(&response)
                    && bytes.len() <= MAX_RESPONSE
                {
                    let _ = write_frame(&mut stream, &bytes, deadline, stopped);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(_) => break,
        }
    }
}

fn transfer(
    stream: &mut Stream,
    bytes: &mut [u8],
    write: bool,
    deadline: Instant,
    stopped: &AtomicBool,
) -> Result<(), ()> {
    let mut position = 0;
    while position < bytes.len() {
        if stopped.load(Ordering::Acquire) || Instant::now() >= deadline {
            return Err(());
        }
        let result = if write {
            stream.write(&bytes[position..])
        } else {
            stream.read(&mut bytes[position..])
        };
        match result {
            Ok(0) => return Err(()),
            Ok(count) => position += count,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return Err(()),
        }
    }
    Ok(())
}

fn read_frame(
    stream: &mut Stream,
    limit: usize,
    deadline: Instant,
    stopped: &AtomicBool,
) -> Result<Vec<u8>, ()> {
    let mut header = [0; 4];
    transfer(stream, &mut header, false, deadline, stopped)?;
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > limit {
        return Err(());
    }
    let mut bytes = vec![0; length];
    transfer(stream, &mut bytes, false, deadline, stopped)?;
    Ok(bytes)
}

fn write_frame(
    stream: &mut Stream,
    bytes: &[u8],
    deadline: Instant,
    stopped: &AtomicBool,
) -> Result<(), ()> {
    let mut header = (bytes.len() as u32).to_be_bytes();
    transfer(stream, &mut header, true, deadline, stopped)?;
    transfer(stream, &mut bytes.to_vec(), true, deadline, stopped)
}

/// Send one command to the running application.
fn connect(path: &Path) -> std::io::Result<Stream> {
    let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)?;
    socket.connect_timeout(&socket2::SockAddr::unix(path)?, Duration::from_secs(1))?;
    #[cfg(unix)]
    {
        use std::os::fd::{FromRawFd, IntoRawFd};
        Ok(unsafe { Stream::from_raw_fd(socket.into_raw_fd()) })
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{FromRawSocket, IntoRawSocket};
        Ok(unsafe { Stream::from_raw_socket(socket.into_raw_socket()) })
    }
}

pub fn request(state_dir: &Path, command: Command) -> Result<Value, String> {
    let directory = socket_directory(state_dir)?;
    platform::verify_directory(&directory)?;
    let mut stream =
        connect(&directory.join("control.sock")).map_err(|_| UNAVAILABLE.to_owned())?;
    stream
        .set_nonblocking(true)
        .map_err(|_| UNAVAILABLE.to_owned())?;
    let bytes = serde_json::to_vec(&command).map_err(|_| PROTOCOL_ERROR.to_owned())?;
    if bytes.len() > MAX_REQUEST {
        return Err(PROTOCOL_ERROR.to_owned());
    }
    let stopped = AtomicBool::new(false);
    let deadline = Instant::now() + TIMEOUT;
    write_frame(&mut stream, &bytes, deadline, &stopped).map_err(|_| PROTOCOL_ERROR.to_owned())?;
    let bytes = read_frame(&mut stream, MAX_RESPONSE, deadline, &stopped)
        .map_err(|_| PROTOCOL_ERROR.to_owned())?;
    let response: Response =
        serde_json::from_slice(&bytes).map_err(|_| PROTOCOL_ERROR.to_owned())?;
    if response.ok {
        Ok(response.value)
    } else {
        Err(PROTOCOL_ERROR.to_owned())
    }
}

/// Resolve Tauri's `app_local_data_dir` for the fixed application identifier.
pub fn default_state_dir() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("RDP_QUICK_STATE_DIR") {
        return Ok(PathBuf::from(path));
    }
    dirs::data_local_dir()
        .map(|path| path.join("com.rdpquick.launcher"))
        .ok_or_else(|| UNAVAILABLE.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_endpoint_round_trip_and_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let server = start(
            directory.path(),
            Arc::new(|command| Ok(json!({"received": command}))),
        )
        .unwrap();
        for command in [
            Command::Show,
            Command::Hide,
            Command::Toggle,
            Command::Status,
            Command::List,
            Command::Connect { id: None },
            Command::Connect {
                id: Some("sample".into()),
            },
        ] {
            assert_eq!(
                request(directory.path(), command.clone()).unwrap(),
                json!({"received": command})
            );
        }
        assert!(start(directory.path(), Arc::new(|_| Ok(Value::Null))).is_err());
        drop(server);
        assert!(request(directory.path(), Command::Status).is_err());
        let server = start(
            directory.path(),
            Arc::new(|_| Err("sensitive detail".into())),
        )
        .unwrap();
        assert_eq!(
            request(directory.path(), Command::Status).unwrap_err(),
            PROTOCOL_ERROR
        );
        drop(server);
    }

    #[test]
    fn rejects_foreign_file_and_bad_frame() {
        let directory = tempfile::tempdir().unwrap();
        let server = start(directory.path(), Arc::new(|_| Ok(Value::Null))).unwrap();
        let socket = socket_directory(directory.path())
            .unwrap()
            .join("control.sock");
        let mut client = Stream::connect(&socket).unwrap();
        client.write_all(&u32::MAX.to_be_bytes()).unwrap();
        drop(client);
        assert_eq!(
            request(directory.path(), Command::Status).unwrap(),
            Value::Null
        );
        drop(server);
        fs::write(&socket, b"unrelated").unwrap();
        assert!(start(directory.path(), Arc::new(|_| Ok(Value::Null))).is_err());
        assert_eq!(fs::read(&socket).unwrap(), b"unrelated");
    }

    #[test]
    fn recovers_recorded_stale_socket() {
        let directory = tempfile::tempdir().unwrap();
        let control = socket_directory(directory.path()).unwrap();
        platform::private_directory(&control).unwrap();
        let socket = control.join("control.sock");
        let listener = Listener::bind(&socket).unwrap();
        let identity = platform::identity(&socket).unwrap();
        let mut lock = platform::open_lock(&control.join("instance.lock")).unwrap();
        lock.write_all(&serde_json::to_vec(&identity).unwrap())
            .unwrap();
        drop(lock);
        drop(listener);
        let server = start(directory.path(), Arc::new(|_| Ok(Value::Bool(true)))).unwrap();
        assert_eq!(
            request(directory.path(), Command::Status).unwrap(),
            Value::Bool(true)
        );
        drop(server);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_existing_nonprivate_directory() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let control = socket_directory(directory.path()).unwrap();
        fs::create_dir(&control).unwrap();
        fs::set_permissions(&control, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(start(directory.path(), Arc::new(|_| Ok(Value::Null))).is_err());
        assert_eq!(
            fs::metadata(control).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}
