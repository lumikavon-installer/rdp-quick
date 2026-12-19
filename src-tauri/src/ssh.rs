use crate::{SshSettings, credentials::MAX_SSH_PASSWORD_BYTES};
use rdp_quick_core::Profile;
use std::{
    env,
    ffi::OsString,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{self, Child, Command},
    ptr::null_mut,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, MAX_PATH},
    Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
    System::{
        Console::{GetStdHandle, STD_OUTPUT_HANDLE},
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        SystemInformation::GetSystemDirectoryW,
        Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW},
    },
    UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    },
};
use zeroize::Zeroizing;

const ASKPASS_BROKER: &str = "RDP_QUICK_SSH_ASKPASS_BROKER";
const CAPABILITY_LENGTH: usize = 64;
const BROKER_AUTH_LENGTH: usize = size_of::<u32>() + CAPABILITY_LENGTH;
const PASSWORD_PROMPT_SUFFIX: &str = "'s password: ";
const BROKER_LIFETIME: Duration = Duration::from_secs(120);
const BROKER_IO_TIMEOUT: Duration = Duration::from_secs(1);

fn system_ssh() -> io::Result<PathBuf> {
    let mut directory = [0; MAX_PATH as usize];
    let length = unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) };
    let directory = directory
        .get(..length as usize)
        .filter(|written| !written.is_empty() && written.len() < directory.len())
        .ok_or_else(io::Error::last_os_error)?;
    Ok(PathBuf::from(OsString::from_wide(directory)).join("OpenSSH/ssh.exe"))
}

fn ssh_command(settings: &SshSettings, username: &str) -> Result<Command, String> {
    let executable = system_ssh().map_err(|error| format!("无法定位 Windows 系统目录。{error}"))?;
    if !executable.is_file() {
        return Err("请启用 Windows 的 OpenSSH 客户端。".into());
    }
    let mut command = Command::new(executable);
    command
        .creation_flags(CREATE_NEW_CONSOLE)
        .arg("-p")
        .arg(settings.port.to_string());
    if !username.is_empty() {
        command.arg("-l").arg(username);
    }
    if !settings.identity_file.is_empty() {
        command.arg("-i").arg(&settings.identity_file);
    }
    if !settings.certificate_file.is_empty() {
        // OpenSSH parses -o as an ssh_config line, even when passed as one argv element.
        let certificate = settings
            .certificate_file
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        command
            .arg("-o")
            .arg(format!("CertificateFile=\"{certificate}\""));
    }
    Ok(command)
}

fn spawn_error(error: impl std::fmt::Display) -> String {
    format!("无法启动 Windows OpenSSH。{error}")
}

fn password_configuration(command: &Command, host: &str) -> Result<(String, &'static str), String> {
    let configuration = Command::new(command.get_program())
        .creation_flags(CREATE_NO_WINDOW)
        .args(command.get_args())
        .args(["-G", "--", host])
        .output()
        .map_err(spawn_error)?;
    let invalid_configuration = "无法解析 Windows OpenSSH 的目标主机或用户名。";
    if !configuration.status.success() {
        return Err(invalid_configuration.into());
    }
    let configuration =
        String::from_utf8(configuration.stdout).map_err(|_| invalid_configuration)?;
    let value = |prefix| {
        configuration
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .filter(|value| !value.is_empty())
            .ok_or(invalid_configuration)
    };
    let prompt = format!(
        "{}@{}{PASSWORD_PROMPT_SUFFIX}",
        value("user ")?,
        value("hostname ")?
    );
    let host_key_checking = match value("stricthostkeychecking ")? {
        "true" | "yes" => "StrictHostKeyChecking=yes",
        _ => "StrictHostKeyChecking=ask",
    };
    Ok((prompt, host_key_checking))
}

pub fn open(
    profile: &Profile,
    settings: &SshSettings,
    secret: Option<Zeroizing<String>>,
) -> Result<(), String> {
    let (host, _, username) = settings.endpoint(profile);
    let mut command = ssh_command(settings, username)?;
    let Some(secret) = secret.filter(|secret| !settings.has_key_auth() && !secret.is_empty())
    else {
        return command
            .args(["--", host])
            .spawn()
            .map(|_| ())
            .map_err(spawn_error);
    };
    open_with_secret(command, host, secret)
}

fn open_with_secret(
    mut command: Command,
    host: &str,
    secret: Zeroizing<String>,
) -> Result<(), String> {
    if secret.len() > MAX_SSH_PASSWORD_BYTES || secret.contains(['\r', '\n', '\0']) {
        return Err("SSH 密码过长或包含无效字符。".into());
    }

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|error| format!("无法启动本地 SSH 凭据服务。{error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let capability = random_capability().ok_or("无法生成 SSH 凭据凭证。")?;
    let helper = env::current_exe().map_err(|error| error.to_string())?;
    // Restrict saved credentials to OpenSSH's own password prompt. Keyboard-interactive
    // prompts can come from the server and must never receive the saved credential.
    command.args([
        "-o",
        "PreferredAuthentications=password",
        "-o",
        "PasswordAuthentication=yes",
        "-o",
        "NumberOfPasswordPrompts=1",
        "-o",
        "BatchMode=no",
    ]);
    let (expected_prompt, host_key_checking) = password_configuration(&command, host)?;
    command
        .args(["-o", host_key_checking, "--", host])
        .env(ASKPASS_BROKER, format!("{port}:{capability}"))
        .env("SSH_ASKPASS", helper)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env_remove("SSH_ASKPASS_PROMPT");

    let (started, startup) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("ssh-askpass".into())
        .spawn(move || match command.spawn() {
            Ok(child) => {
                let _ = started.send(Ok(()));
                relay_secret(
                    listener,
                    child,
                    capability.as_bytes(),
                    expected_prompt.as_bytes(),
                    secret.as_bytes(),
                );
            }
            Err(error) => {
                let _ = started.send(Err(error));
            }
        })
        .map_err(spawn_error)?;
    startup.recv().map_err(spawn_error)?.map_err(spawn_error)
}

fn random_capability() -> Option<String> {
    let mut random = [0u8; CAPABILITY_LENGTH / 2];
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            random.as_mut_ptr(),
            random.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status == 0).then(|| random.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn relay_secret(
    listener: TcpListener,
    mut child: Child,
    capability: &[u8],
    expected_prompt: &[u8],
    secret: &[u8],
) {
    let expiration = Instant::now() + BROKER_LIFETIME;
    let mut authorization = child.id().to_le_bytes().to_vec();
    authorization.extend_from_slice(capability);
    let mut header = [0; BROKER_AUTH_LENGTH + 1];
    let mut prompt = vec![0; expected_prompt.len() + 1];
    while Instant::now() < expiration && matches!(child.try_wait(), Ok(None)) {
        let (mut client, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(_) => return,
        };
        let deadline = expiration.min(Instant::now() + BROKER_IO_TIMEOUT);
        if client.set_nonblocking(false).is_err()
            || !read_request(&mut client, &mut header, deadline).unwrap_or(false)
            || header[..BROKER_AUTH_LENGTH]
                .iter()
                .zip(&authorization)
                .fold(0, |difference, (left, right)| difference | (left ^ right))
                != 0
        {
            continue;
        }
        let action = header[BROKER_AUTH_LENGTH];
        let response = match action {
            b'c' => b"1".as_slice(),
            b'p' if read_request(&mut client, &mut prompt, deadline).unwrap_or(false)
                && prompt.strip_suffix(&[0]) == Some(expected_prompt) =>
            {
                secret
            }
            _ => continue,
        };
        if let Some(remaining) = expiration
            .checked_duration_since(Instant::now())
            .filter(|time| !time.is_zero())
        {
            let _ = client
                .set_write_timeout(Some(remaining.min(BROKER_IO_TIMEOUT)))
                .and_then(|()| client.write_all(response));
        }
        if action == b'p' {
            return;
        }
    }
}

fn read_request(
    client: &mut TcpStream,
    mut pending: &mut [u8],
    deadline: Instant,
) -> io::Result<bool> {
    while !pending.is_empty() {
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|time| !time.is_zero())
        else {
            return Ok(false);
        };
        client.set_read_timeout(Some(remaining))?;
        let count = client.read(pending)?;
        if count == 0 {
            return Ok(false);
        }
        pending = &mut pending[count..];
    }
    Ok(true)
}

fn parent_process_id() -> Option<u32> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let pid = process::id();
    let mut found = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.th32ProcessID == pid {
            return Some(entry.th32ParentProcessID);
        }
        found = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    None
}

/// Returns false on a normal application start. An askpass invocation returns true on
/// success or exits with status 1 on refusal, before Tauri or Credential Manager starts.
pub fn run_askpass() -> bool {
    let Some(broker) = env::var_os(ASKPASS_BROKER) else {
        return false;
    };
    if askpass(broker).is_err() {
        process::exit(1);
    }
    true
}

fn askpass(broker: OsString) -> Result<(), ()> {
    // OpenSSH consumes the reply through a pipe. Avoid writing to a terminal or file.
    if unsafe { GetFileType(GetStdHandle(STD_OUTPUT_HANDLE)) } != FILE_TYPE_PIPE {
        return Err(());
    }
    let (port, capability) = broker
        .to_str()
        .and_then(|broker| broker.split_once(':'))
        .ok_or(())?;
    let port = port.parse::<u16>().map_err(|_| ())?;
    if port == 0
        || capability.len() != CAPABILITY_LENGTH
        || !capability.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(());
    }

    let mut args = env::args_os().skip(1);
    let prompt = args.next().ok_or(())?;
    let prompt = prompt.to_str().ok_or(())?;
    if args.next().is_some() {
        return Err(());
    }
    let hint = env::var_os("SSH_ASKPASS_PROMPT");
    // Windows OpenSSH 9.5 may omit the confirmation hint.
    let action = match hint.as_deref() {
        hint if hint.is_none_or(|hint| hint == "confirm") && is_host_key_prompt(prompt) => b'c',
        None if prompt.ends_with(PASSWORD_PROMPT_SUFFIX) => b'p',
        _ => return Err(()),
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut client = TcpStream::connect_timeout(&address, BROKER_IO_TIMEOUT).map_err(|_| ())?;
    client
        .set_write_timeout(Some(BROKER_IO_TIMEOUT))
        .map_err(|_| ())?;
    client
        .set_read_timeout(Some(BROKER_IO_TIMEOUT))
        .map_err(|_| ())?;
    // A jump host can use the same username and hostname on a different port.
    let mut request = parent_process_id().ok_or(())?.to_le_bytes().to_vec();
    request.extend_from_slice(capability.as_bytes());
    request.push(action);
    if action == b'p' {
        request.extend_from_slice(prompt.as_bytes());
        request.push(0);
    }
    client.write_all(&request).map_err(|_| ())?;
    client.shutdown(Shutdown::Write).map_err(|_| ())?;
    let mut response = Zeroizing::new(Vec::with_capacity(MAX_SSH_PASSWORD_BYTES + 1));
    client
        .take((MAX_SSH_PASSWORD_BYTES + 1) as u64)
        .read_to_end(&mut response)
        .map_err(|_| ())?;
    if action == b'c' {
        if response.as_slice() != b"1" || !confirm_host_key(prompt) {
            return Err(());
        }
        response.clear();
        response.extend_from_slice(b"yes");
    }
    if response.is_empty() || response.len() > MAX_SSH_PASSWORD_BYTES {
        return Err(());
    }
    response.push(b'\n');
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(&response)
        .and_then(|()| stdout.flush())
        .map_err(|_| ())
}

fn is_host_key_prompt(prompt: &str) -> bool {
    prompt.starts_with("The authenticity of host '")
        && prompt.contains("key fingerprint is ")
        && prompt.ends_with("Are you sure you want to continue connecting (yes/no/[fingerprint])? ")
}

fn confirm_host_key(prompt: &str) -> bool {
    let message: Vec<u16> = prompt.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "Windows OpenSSH".encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}
