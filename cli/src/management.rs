use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionClient {
    Rdp,
    Mstsc,
    Ssh,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ProfilePatch {
    pub name: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub domain: Option<String>,
    /// An empty group selector moves the connection to Ungrouped.
    pub group: Option<String>,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub inherit_resolution: bool,
    pub color_depth: Option<u8>,
    pub scale_percent: Option<u16>,
    pub clipboard: Option<bool>,
    pub drives: Option<bool>,
    pub printers: Option<bool>,
    pub smart_cards: Option<bool>,
    pub ssh_port: Option<u16>,
    pub ssh_user: Option<String>,
    pub ssh_key: Option<String>,
    pub ssh_certificate: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct ConnectionSecret(String);

impl ConnectionSecret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn into_zeroizing(mut self) -> Zeroizing<String> {
        Zeroizing::new(std::mem::take(&mut self.0))
    }
}

impl fmt::Debug for ConnectionSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ConnectionSecret(..)")
    }
}

impl Drop for ConnectionSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CredentialEdit {
    Set { secret: ConnectionSecret },
    Clear,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Management {
    Groups,
    GroupAdd {
        name: String,
    },
    GroupRename {
        group: String,
        name: String,
    },
    GroupDelete {
        group: String,
    },
    Connections {
        group: Option<String>,
    },
    ConnectionShow {
        selector: String,
    },
    ConnectionAdd {
        settings: ProfilePatch,
        rdp_credential: Option<CredentialEdit>,
        ssh_credential: Option<CredentialEdit>,
    },
    ConnectionEdit {
        selector: String,
        settings: ProfilePatch,
        rdp_credential: Option<CredentialEdit>,
        ssh_credential: Option<CredentialEdit>,
    },
    ConnectionDelete {
        selector: String,
    },
    ConnectionMove {
        selector: String,
        group: Option<String>,
    },
    SetDefault {
        selector: Option<String>,
    },
    Open {
        selector: Option<String>,
        via: ConnectionClient,
    },
}
