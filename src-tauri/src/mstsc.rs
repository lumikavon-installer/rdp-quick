use std::{
    ffi::OsString,
    io::{self, Write},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    process::Command,
    ptr::null_mut,
    time::Instant,
};
use tempfile::TempPath;
use windows_sys::Win32::{
    Foundation::MAX_PATH,
    System::{
        EventLog::{
            EVT_HANDLE, EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection,
            EvtRender, EvtRenderEventXml,
        },
        SystemInformation::GetSystemDirectoryW,
    },
};

struct EventHandle(EVT_HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { EvtClose(self.0) };
        }
    }
}

fn failed_tls_handshake(pid: u32, elapsed_ms: u128) -> bool {
    let query = format!(
        "*[System[Execution[@ProcessID={pid}] and TimeCreated[timediff(@SystemTime) <= {elapsed_ms}]]] \
         and (*[System[EventID=1025]] or *[System[EventID=226] and \
         EventData[Data[@Name='StateTransitionName']='RDPClient_SSL' and \
         Data[@Name='EventName']='TsSslEventHandshakeContinueFailed']])"
    );
    let channel = windows_sys::w!("Microsoft-Windows-TerminalServices-RDPClient/Operational");
    let query: Vec<u16> = query.encode_utf16().chain([0]).collect();
    let results = EventHandle(unsafe {
        EvtQuery(
            0,
            channel,
            query.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    });
    let mut event = EventHandle(0);
    let mut returned = 0;
    if results.0 == 0 || unsafe { EvtNext(results.0, 1, &mut event.0, 0, 0, &mut returned) } == 0 {
        return false;
    }
    let mut bytes = 0;
    let mut properties = 0;
    unsafe {
        EvtRender(
            0,
            event.0,
            EvtRenderEventXml,
            0,
            null_mut(),
            &mut bytes,
            &mut properties,
        )
    };
    if bytes == 0 {
        return false;
    }
    let mut xml = vec![0u16; bytes as usize / 2];
    if unsafe {
        EvtRender(
            0,
            event.0,
            EvtRenderEventXml,
            bytes,
            xml.as_mut_ptr().cast(),
            &mut bytes,
            &mut properties,
        )
    } == 0
    {
        return false;
    }
    // Event 1025 means a connection succeeded after any earlier handshake failure.
    String::from_utf16_lossy(&xml).contains("<EventID>226</EventID>")
}

fn system_client() -> io::Result<PathBuf> {
    let mut directory = vec![0; MAX_PATH as usize];
    loop {
        let length =
            unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < directory.len() {
            return Ok(PathBuf::from(OsString::from_wide(&directory[..length])).join("mstsc.exe"));
        }
        directory.resize(length, 0);
    }
}

fn stage_profile(contents: &str) -> io::Result<TempPath> {
    let mut rdp_file = tempfile::Builder::new()
        .prefix("rdp-quick-")
        .suffix(".rdp")
        .tempfile()?;
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(contents.encode_utf16().flat_map(u16::to_le_bytes));
    rdp_file.write_all(&bytes)?;
    Ok(rdp_file.into_temp_path())
}

pub fn open(contents: &str, on_tls_failure: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let executable =
        system_client().map_err(|error| format!("无法定位 Windows 系统目录。{error}"))?;
    let rdp_path =
        stage_profile(contents).map_err(|error| format!("无法写入临时 RDP 文件。{error}"))?;
    let started = Instant::now();
    let mut client = Command::new(executable)
        .arg(rdp_path.as_os_str())
        .spawn()
        .map_err(|error| format!("无法启动 mstsc。{error}"))?;
    // Keep the profile available until the mstsc child exits.
    tauri::async_runtime::spawn_blocking(move || {
        let _profile = rdp_path;
        if client.wait().is_ok() && failed_tls_handshake(client.id(), started.elapsed().as_millis())
        {
            on_tls_failure();
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::stage_profile;
    use std::fs;

    #[test]
    fn stages_unicode_rdp_file_and_removes_it_on_drop() {
        let contents = "username:s:研发\\用户𠀀\r\n";
        let rdp_path = stage_profile(contents).unwrap();
        let path = rdp_path.to_path_buf();
        assert_eq!(path.extension().unwrap(), "rdp");
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..2], &[0xff, 0xfe]);
        let code_units = bytes[2..]
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect::<Vec<_>>();
        assert_eq!(String::from_utf16(&code_units).unwrap(), contents);
        drop(rdp_path);
        assert!(!path.exists());
    }
}
