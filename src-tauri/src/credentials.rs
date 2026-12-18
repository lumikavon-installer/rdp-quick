use rdp_quick_core::{Profile, valid_id};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
        CredDeleteW, CredFree, CredReadW, CredWriteW,
    },
};
use zeroize::{Zeroize, Zeroizing};

const MAX_PASSWORD_BYTES: usize = 1024;
const TARGET_PREFIX: &str = "rdp-quick/profile/";

pub fn valid_password(password: &str) -> bool {
    !password.is_empty() && password.len() <= MAX_PASSWORD_BYTES && !password.contains('\0')
}

fn target(id: &str) -> Result<Vec<u16>, String> {
    if !valid_id(id) {
        return Err("Invalid credential profile ID".into());
    }
    Ok(format!("{TARGET_PREFIX}{id}")
        .encode_utf16()
        .chain(Some(0))
        .collect())
}

fn binding(profile: &Profile) -> Result<Vec<u8>, String> {
    let profile = profile.clone().checked()?;
    let mut binding = b"rdp-quick-credential-v1\0".to_vec();
    for value in [&profile.id, &profile.host, &profile.user, &profile.domain] {
        binding.extend_from_slice(&(value.len() as u32).to_le_bytes());
        binding.extend_from_slice(value.as_bytes());
    }
    binding.extend_from_slice(&profile.port.to_le_bytes());
    Ok(binding)
}

fn failure(action: &str, code: u32) -> String {
    format!("Windows Credential Manager {action} failed ({code})")
}

pub struct Credential(*mut CREDENTIALW);

impl Credential {
    pub fn snapshot(id: &str) -> Result<Option<Self>, String> {
        let target = target(id)?;
        let mut credential = std::ptr::null_mut();
        if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } != 0 {
            return Ok(Some(Self(credential)));
        }
        let code = unsafe { GetLastError() };
        if code == ERROR_NOT_FOUND {
            Ok(None)
        } else {
            Err(failure("read", code))
        }
    }

    pub fn restore(&self) -> Result<(), String> {
        if unsafe { CredWriteW(self.0, 0) } == 0 {
            return Err(failure("restore", unsafe { GetLastError() }));
        }
        Ok(())
    }
}

impl Drop for Credential {
    fn drop(&mut self) {
        unsafe {
            let credential = &mut *self.0;
            if !credential.CredentialBlob.is_null() && credential.CredentialBlobSize != 0 {
                std::slice::from_raw_parts_mut(
                    credential.CredentialBlob,
                    credential.CredentialBlobSize as usize,
                )
                .zeroize();
            }
            CredFree(self.0.cast());
        }
    }
}

pub fn read(profile: &Profile) -> Result<Option<Zeroizing<String>>, String> {
    let binding = binding(profile)?;
    let Some(credential) = Credential::snapshot(&profile.id)? else {
        return Ok(None);
    };
    let stored = unsafe { &*credential.0 };
    if stored.CredentialBlob.is_null() || stored.CredentialBlobSize > CRED_MAX_CREDENTIAL_BLOB_SIZE
    {
        return Err("Invalid stored credential".into());
    }
    let blob = unsafe {
        std::slice::from_raw_parts(stored.CredentialBlob, stored.CredentialBlobSize as usize)
    };
    let Some(secret) = blob.strip_prefix(binding.as_slice()) else {
        return Ok(None);
    };
    let secret = std::str::from_utf8(secret).map_err(|_| "Invalid stored credential")?;
    if !valid_password(secret) {
        return Err("Invalid stored credential".into());
    }
    Ok(Some(Zeroizing::new(secret.to_owned())))
}

pub fn write(profile: &Profile, password: &str) -> Result<(), String> {
    if !valid_password(password) {
        return Err("Invalid credential".into());
    }
    let mut target = target(&profile.id)?;
    let mut blob = Zeroizing::new(binding(profile)?);
    blob.extend_from_slice(password.as_bytes());
    if blob.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err("Credential exceeds Windows storage limit".into());
    }
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        return Err(failure("write", unsafe { GetLastError() }));
    }
    Ok(())
}

pub fn remove(id: &str) -> Result<(), String> {
    let target = target(id)?;
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let code = unsafe { GetLastError() };
        if code != ERROR_NOT_FOUND {
            return Err(failure("delete", code));
        }
    }
    Ok(())
}
