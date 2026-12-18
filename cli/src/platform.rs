use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::Path,
};

const ERROR: &str = "RDP Quick is not running or its control endpoint is unavailable";

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Identity(u64, u64);

fn safe_path(path: &Path) -> Result<(), String> {
    for component in path.ancestors() {
        match fs::symlink_metadata(component) {
            Ok(metadata) => {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if metadata.file_attributes() & 0x400 != 0 {
                        return Err(ERROR.into());
                    }
                }
                if metadata.file_type().is_symlink() {
                    return Err(ERROR.into());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(ERROR.into()),
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn private_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    safe_path(path)?;
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(ERROR.into()),
    }
    verify_directory(path)
}

#[cfg(unix)]
pub(crate) fn verify_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    safe_path(path)?;
    let metadata = fs::symlink_metadata(path).map_err(|_| ERROR.to_owned())?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o777 != 0o700
    {
        return Err(ERROR.into());
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn identity(path: &Path) -> Result<Identity, String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let metadata = fs::symlink_metadata(path).map_err(|_| ERROR.to_owned())?;
    if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(ERROR.into());
    }
    Ok(Identity(metadata.dev(), metadata.ino()))
}

pub(crate) fn open_lock(path: &Path) -> Result<File, String> {
    safe_path(path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        let file = options.open(path).map_err(|_| ERROR.to_owned())?;
        let metadata = file.metadata().map_err(|_| ERROR.to_owned())?;
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.nlink() != 1
            || metadata.mode() & 0o077 != 0
        {
            return Err(ERROR.into());
        }
        Ok(file)
    }
    #[cfg(windows)]
    {
        let file = options.open(path).map_err(|_| ERROR.to_owned())?;
        if !file.metadata().map_err(|_| ERROR.to_owned())?.is_file() {
            return Err(ERROR.into());
        }
        Ok(file)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::Threading::*,
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    struct Descriptor(PSECURITY_DESCRIPTOR);
    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe {
                LocalFree(self.0);
            }
        }
    }

    fn descriptor() -> Result<Descriptor, String> {
        unsafe {
            let mut token = ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(ERROR.into());
            }
            let mut needed = 0;
            GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
            let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            let result = GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
            );
            CloseHandle(token);
            if result == 0 {
                return Err(ERROR.into());
            }
            let user = &*(buffer.as_ptr() as *const TOKEN_USER);
            let mut sid = ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut sid) == 0 {
                return Err(ERROR.into());
            }
            let mut length = 0;
            while *sid.add(length) != 0 {
                length += 1;
            }
            let user_sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid, length));
            LocalFree(sid.cast());
            let sddl: Vec<u16> = format!("O:{user_sid}D:P(A;OICI;FA;;;{user_sid})")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut security = ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut security,
                ptr::null_mut(),
            ) == 0
            {
                return Err(ERROR.into());
            }
            Ok(Descriptor(security))
        }
    }

    pub(crate) fn private_directory(path: &Path) -> Result<(), String> {
        safe_path(path)?;
        let security = descriptor()?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: security.0,
            bInheritHandle: 0,
        };
        unsafe {
            if CreateDirectoryW(wide(path).as_ptr(), &attributes) == 0
                && GetLastError() != ERROR_ALREADY_EXISTS
            {
                return Err(ERROR.into());
            }
        }
        verify_directory(path)
    }

    pub(crate) fn verify_directory(path: &Path) -> Result<(), String> {
        safe_path(path)?;
        if !fs::symlink_metadata(path)
            .map_err(|_| ERROR.to_owned())?
            .is_dir()
        {
            return Err(ERROR.into());
        }
        unsafe {
            let expected = descriptor()?;
            let mut needed = 0;
            let flags = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
            GetFileSecurityW(wide(path).as_ptr(), flags, ptr::null_mut(), 0, &mut needed);
            if needed == 0 {
                return Err(ERROR.into());
            }
            let mut storage = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
            let actual = storage.as_mut_ptr().cast::<c_void>();
            if GetFileSecurityW(wide(path).as_ptr(), flags, actual, needed, &mut needed) == 0 {
                return Err(ERROR.into());
            }
            let (mut actual_owner, mut expected_owner) = (ptr::null_mut(), ptr::null_mut());
            let mut defaulted = 0;
            if GetSecurityDescriptorOwner(actual, &mut actual_owner, &mut defaulted) == 0
                || GetSecurityDescriptorOwner(expected.0, &mut expected_owner, &mut defaulted) == 0
                || EqualSid(actual_owner, expected_owner) == 0
            {
                return Err(ERROR.into());
            }
            let (mut actual_acl, mut expected_acl) = (ptr::null_mut(), ptr::null_mut());
            let mut present = 0;
            if GetSecurityDescriptorDacl(actual, &mut present, &mut actual_acl, &mut defaulted) == 0
                || present == 0
                || actual_acl.is_null()
            {
                return Err(ERROR.into());
            }
            if GetSecurityDescriptorDacl(
                expected.0,
                &mut present,
                &mut expected_acl,
                &mut defaulted,
            ) == 0
                || expected_acl.is_null()
            {
                return Err(ERROR.into());
            }
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(actual, &mut control, &mut revision) == 0
                || control & SE_DACL_PROTECTED == 0
            {
                return Err(ERROR.into());
            }
            let actual_acl = &*actual_acl;
            let expected_acl = &*expected_acl;
            if actual_acl.AceCount != 1 || expected_acl.AceCount != 1 {
                return Err(ERROR.into());
            }
            let (mut actual_ace, mut expected_ace) = (ptr::null_mut(), ptr::null_mut());
            if GetAce(actual_acl as *const _ as *const _, 0, &mut actual_ace) == 0
                || GetAce(expected_acl as *const _ as *const _, 0, &mut expected_ace) == 0
            {
                return Err(ERROR.into());
            }
            let actual_ace = &*(actual_ace as *const ACCESS_ALLOWED_ACE);
            let expected_ace = &*(expected_ace as *const ACCESS_ALLOWED_ACE);
            if actual_ace.Header.AceType != expected_ace.Header.AceType
                || actual_ace.Header.AceFlags != expected_ace.Header.AceFlags
                || actual_ace.Mask != expected_ace.Mask
                || EqualSid(
                    (&actual_ace.SidStart as *const u32).cast_mut().cast(),
                    (&expected_ace.SidStart as *const u32).cast_mut().cast(),
                ) == 0
            {
                return Err(ERROR.into());
            }
            Ok(())
        }
    }

    pub(crate) fn identity(path: &Path) -> Result<Identity, String> {
        safe_path(path.parent().ok_or_else(|| ERROR.to_owned())?)?;
        unsafe {
            let handle = CreateFileW(
                wide(path).as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                return Err(ERROR.into());
            }
            let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            let result = GetFileInformationByHandle(handle, &mut info);
            let mut tag: FILE_ATTRIBUTE_TAG_INFO = std::mem::zeroed();
            let tag_result = GetFileInformationByHandleEx(
                handle,
                FileAttributeTagInfo,
                (&mut tag as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            );
            CloseHandle(handle);
            if result == 0 || tag_result == 0 || tag.ReparseTag != 0x80000023 {
                return Err(ERROR.into());
            }
            Ok(Identity(
                info.dwVolumeSerialNumber.into(),
                (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            ))
        }
    }
}

#[cfg(windows)]
pub(crate) use windows::{identity, private_directory, verify_directory};
