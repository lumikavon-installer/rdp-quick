use std::{
    ffi::OsString,
    io::{self, Write},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    process::Command,
};
use tempfile::TempPath;
use windows_sys::Win32::{Foundation::MAX_PATH, System::SystemInformation::GetSystemDirectoryW};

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

pub fn open(contents: &str) -> Result<(), String> {
    let executable =
        system_client().map_err(|error| format!("无法定位 Windows 系统目录。{error}"))?;
    let rdp_path =
        stage_profile(contents).map_err(|error| format!("无法写入临时 RDP 文件。{error}"))?;
    let mut client = Command::new(executable)
        .arg(rdp_path.as_os_str())
        .spawn()
        .map_err(|error| format!("无法启动 mstsc。{error}"))?;
    // Keep the profile available until the mstsc child exits.
    tauri::async_runtime::spawn_blocking(move || {
        let _ = client.wait();
        drop(rdp_path);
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
