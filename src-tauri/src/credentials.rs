use crate::{CredentialKind, SshSettings};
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
// OpenSSH reserves two bytes of its askpass buffer for the newline and NUL.
pub(crate) const MAX_SSH_PASSWORD_BYTES: usize = 1022;
const TARGET_PREFIX: &str = "rdp-quick/profile/";
const SSH_TARGET_PREFIX: &str = "rdp-quick/ssh/";

pub fn valid_password(password: &str) -> bool {
    !password.is_empty() && password.len() <= MAX_PASSWORD_BYTES && !password.contains('\0')
}

pub(crate) fn valid_secret(kind: CredentialKind, secret: &str) -> bool {
    valid_password(secret)
        && (kind == CredentialKind::Rdp
            || (secret.len() <= MAX_SSH_PASSWORD_BYTES && !secret.chars().any(char::is_control)))
}

fn target(kind: CredentialKind, id: &str) -> Result<Vec<u16>, String> {
    if !valid_id(id) {
        return Err("Invalid credential profile ID".into());
    }
    let mut target: Vec<u16> = match kind {
        CredentialKind::Rdp => TARGET_PREFIX,
        CredentialKind::Ssh => SSH_TARGET_PREFIX,
    }
    .encode_utf16()
    .collect();
    match kind {
        CredentialKind::Rdp => target.extend(id.encode_utf16()),
        CredentialKind::Ssh => {
            // Windows credential targets are case-insensitive, but profile IDs are case-sensitive.
            const HEX: &[u8; 16] = b"0123456789abcdef";
            target.extend(id.bytes().flat_map(|byte| {
                [
                    HEX[(byte >> 4) as usize] as u16,
                    HEX[(byte & 15) as usize] as u16,
                ]
            }));
        }
    }
    target.push(0);
    Ok(target)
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

fn ssh_binding(profile: &Profile, settings: &SshSettings) -> Vec<u8> {
    let (host, port, username) = settings.endpoint(profile);
    let mut binding = b"rdp-quick-ssh-credential-v1\0".to_vec();
    for value in [profile.id.as_str(), host, username] {
        binding.extend_from_slice(&(value.len() as u32).to_le_bytes());
        binding.extend_from_slice(value.as_bytes());
    }
    binding.extend_from_slice(&port.to_le_bytes());
    binding
}

fn failure(action: &str, code: u32) -> String {
    format!("Windows Credential Manager {action} failed ({code})")
}

pub struct Credential(*mut CREDENTIALW);

impl Credential {
    pub(crate) fn snapshot(kind: CredentialKind, id: &str) -> Result<Option<Self>, String> {
        let target = target(kind, id)?;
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
    read_bound(CredentialKind::Rdp, &profile.id, &binding(profile)?)
}

pub(crate) fn read_ssh(
    profile: &Profile,
    settings: &SshSettings,
) -> Result<Option<Zeroizing<String>>, String> {
    if settings.effective_username(profile).is_empty() {
        return Ok(None);
    }
    read_bound(
        CredentialKind::Ssh,
        &profile.id,
        &ssh_binding(profile, settings),
    )
}

fn read_bound(
    kind: CredentialKind,
    id: &str,
    binding: &[u8],
) -> Result<Option<Zeroizing<String>>, String> {
    let Some(credential) = Credential::snapshot(kind, id)? else {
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
    let Some(secret) = blob.strip_prefix(binding) else {
        return Ok(None);
    };
    let secret = std::str::from_utf8(secret).map_err(|_| "Invalid stored credential")?;
    if !valid_secret(kind, secret) {
        return Err("Invalid stored credential".into());
    }
    Ok(Some(Zeroizing::new(secret.to_owned())))
}

pub(crate) fn write(
    kind: CredentialKind,
    profile: &Profile,
    settings: &SshSettings,
    secret: &str,
) -> Result<(), String> {
    if !valid_secret(kind, secret) {
        return Err("Invalid credential".into());
    }
    let mut target = target(kind, &profile.id)?;
    let mut blob = Zeroizing::new(match kind {
        CredentialKind::Rdp => binding(profile)?,
        CredentialKind::Ssh => ssh_binding(profile, settings),
    });
    blob.extend_from_slice(secret.as_bytes());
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

pub(crate) fn remove(kind: CredentialKind, id: &str) -> Result<(), String> {
    let target = target(kind, id)?;
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let code = unsafe { GetLastError() };
        if code != ERROR_NOT_FOUND {
            return Err(failure("delete", code));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_targets_and_bindings_are_independent_of_rdp_credentials() {
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "id": "Office", "name": "Office", "host": "office.example", "port": 3389,
            "user": "alice", "domain": "work", "width": null, "height": null,
            "fullscreen": false, "multimon": false, "engine": "activex", "advanced": {}
        }))
        .unwrap();
        let rdp_target = target(CredentialKind::Rdp, &profile.id).unwrap();
        assert_eq!(
            String::from_utf16(&rdp_target).unwrap(),
            "rdp-quick/profile/Office\0"
        );
        let ssh_target = target(CredentialKind::Ssh, &profile.id).unwrap();
        assert_ne!(ssh_target, rdp_target);
        assert_ne!(ssh_target, target(CredentialKind::Ssh, "office").unwrap());

        let mut settings = SshSettings::default();
        let original = ssh_binding(&profile, &settings);
        profile.port = 3390;
        profile.domain = "other".into();
        assert_eq!(original, ssh_binding(&profile, &settings));
        settings.username = "alice".into();
        profile.user = "bob".into();
        assert_eq!(original, ssh_binding(&profile, &settings));
        settings.username.clear();
        assert_ne!(original, ssh_binding(&profile, &settings));
        settings.username = "alice".into();
        settings.port = 2222;
        assert_ne!(original, ssh_binding(&profile, &settings));
        settings.port = 22;
        profile.host = "other.example".into();
        assert_ne!(original, ssh_binding(&profile, &settings));
        profile.host = "office.example".into();
        profile.id = "another".into();
        assert_ne!(original, ssh_binding(&profile, &settings));
    }
}
