use clap::{Args, Parser, Subcommand, ValueEnum};
use rdp_quick_cli::{
    Command, ConnectionClient, ConnectionSecret, CredentialEdit, Management, ProfilePatch,
};
use std::{
    fs::File,
    io::{self, Read},
};
use zeroize::Zeroizing;

const MAX_CREDENTIAL_BYTES: usize = 4096;
const CREDENTIAL_READ_ERROR: &str = "Could not read the credential from standard input.";
const CREDENTIAL_PIPE_ERROR: &str = "Pipe the credential into standard input.";

#[derive(Parser)]
#[command(name = "rdp-quick-cli", about = "Control a running RDP Quick instance")]
pub(crate) struct Arguments {
    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

#[derive(Subcommand)]
pub(crate) enum CliCommand {
    /// Show the application window.
    Show,
    /// Hide the application window.
    Hide,
    /// Toggle the application window.
    Toggle,
    /// Show application status.
    Status,
    /// List saved connections.
    List,
    /// Manage groups.
    #[command(subcommand)]
    Group(GroupCommand),
    /// Manage saved connections.
    #[command(subcommand)]
    Connection(Box<ConnectionCommand>),
    /// Open a saved connection or the default connection.
    Connect(ConnectArguments),
}

impl CliCommand {
    pub(crate) fn into_wire(self) -> Result<Command, &'static str> {
        Ok(match self {
            Self::Show => Command::Show,
            Self::Hide => Command::Hide,
            Self::Toggle => Command::Toggle,
            Self::Status => Command::Status,
            Self::List => Command::List,
            Self::Group(group) => Command::Manage {
                operation: group.into(),
            },
            Self::Connection(connection) => connection.into_wire()?,
            Self::Connect(connection) => connection.into_wire(),
        })
    }
}

#[derive(Subcommand)]
pub(crate) enum GroupCommand {
    /// List groups.
    List,
    /// Add a group.
    #[command(visible_alias = "create")]
    Add { name: String },
    /// Rename a group by ID or name.
    Rename { group: String, name: String },
    /// Delete a group by ID or name.
    Delete { group: String },
}

impl From<GroupCommand> for Management {
    fn from(command: GroupCommand) -> Self {
        match command {
            GroupCommand::List => Self::Groups,
            GroupCommand::Add { name } => Self::GroupAdd { name },
            GroupCommand::Rename { group, name } => Self::GroupRename { group, name },
            GroupCommand::Delete { group } => Self::GroupDelete { group },
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum ConnectionCommand {
    /// List saved connections, optionally filtered by group ID or name.
    List {
        #[arg(long)]
        group: Option<String>,
    },
    /// Show a saved connection.
    Show {
        #[arg(value_name = "ID_OR_NAME")]
        selector: String,
    },
    /// Add a saved connection.
    Add {
        name: String,
        host: String,
        #[command(flatten)]
        settings: ProfileOptions,
        #[command(flatten)]
        credentials: CredentialOptions,
    },
    /// Edit a saved connection.
    #[command(visible_alias = "update")]
    Edit {
        #[arg(value_name = "ID_OR_NAME")]
        selector: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        host: Option<String>,
        #[command(flatten)]
        settings: ProfileOptions,
        #[command(flatten)]
        credentials: CredentialOptions,
    },
    /// Delete a saved connection.
    Delete {
        #[arg(value_name = "ID_OR_NAME")]
        selector: String,
    },
    /// Move a saved connection to a group or to Ungrouped.
    Move {
        #[arg(value_name = "ID_OR_NAME")]
        selector: String,
        #[arg(required_unless_present = "ungrouped")]
        group: Option<String>,
        #[arg(long, conflicts_with = "group")]
        ungrouped: bool,
    },
    /// Set or clear the default connection.
    Default {
        #[arg(value_name = "ID_OR_NAME", required_unless_present = "clear")]
        selector: Option<String>,
        #[arg(long, conflicts_with = "selector")]
        clear: bool,
    },
    /// Open a saved connection or the default connection.
    Connect(ConnectArguments),
}

impl ConnectionCommand {
    fn into_wire(self) -> Result<Command, &'static str> {
        let operation = match self {
            Self::List { group } => Management::Connections { group },
            Self::Show { selector } => Management::ConnectionShow { selector },
            Self::Add {
                name,
                host,
                settings,
                credentials,
            } => {
                let (rdp_credential, ssh_credential) = credentials.into_edits()?;
                Management::ConnectionAdd {
                    settings: settings.into_patch(Some(name), Some(host)),
                    rdp_credential,
                    ssh_credential,
                }
            }
            Self::Edit {
                selector,
                name,
                host,
                settings,
                credentials,
            } => {
                let (rdp_credential, ssh_credential) = credentials.into_edits()?;
                Management::ConnectionEdit {
                    selector,
                    settings: settings.into_patch(name, host),
                    rdp_credential,
                    ssh_credential,
                }
            }
            Self::Delete { selector } => Management::ConnectionDelete { selector },
            Self::Move {
                selector, group, ..
            } => Management::ConnectionMove { selector, group },
            Self::Default { selector, .. } => Management::SetDefault { selector },
            Self::Connect(connection) => return Ok(connection.into_wire()),
        };
        Ok(Command::Manage { operation })
    }
}

#[derive(Args)]
pub(crate) struct ConnectArguments {
    #[arg(value_name = "ID_OR_NAME")]
    selector: Option<String>,
    /// Select the client used to open the connection.
    #[arg(long, value_enum, default_value = "rdp")]
    via: ClientOption,
}

impl ConnectArguments {
    fn into_wire(self) -> Command {
        let via = match self.via {
            ClientOption::Rdp => return Command::Connect { id: self.selector },
            ClientOption::Mstsc => ConnectionClient::Mstsc,
            ClientOption::Ssh => ConnectionClient::Ssh,
        };
        Command::Manage {
            operation: Management::Open {
                selector: self.selector,
                via,
            },
        }
    }
}

#[derive(Clone, ValueEnum)]
enum ClientOption {
    Rdp,
    Mstsc,
    Ssh,
}

#[derive(Args)]
pub(crate) struct ProfileOptions {
    #[arg(long)]
    port: Option<u16>,
    #[arg(long)]
    user: Option<String>,
    #[arg(long)]
    domain: Option<String>,
    /// Group ID or name. An empty value selects Ungrouped.
    #[arg(long)]
    group: Option<String>,
    /// Remove the group assignment.
    #[arg(long, conflicts_with = "group")]
    ungrouped: bool,
    #[arg(long)]
    width: Option<u16>,
    #[arg(long)]
    height: Option<u16>,
    /// Use the application's default resolution.
    #[arg(long, conflicts_with_all = ["width", "height"])]
    inherit_resolution: bool,
    #[arg(long)]
    color_depth: Option<u8>,
    /// Set the display scale as a percentage.
    #[arg(long)]
    scale: Option<u16>,
    #[arg(long)]
    clipboard: Option<bool>,
    #[arg(long)]
    drives: Option<bool>,
    #[arg(long)]
    printers: Option<bool>,
    #[arg(long)]
    smart_cards: Option<bool>,
    #[arg(long)]
    ssh_port: Option<u16>,
    #[arg(long)]
    ssh_user: Option<String>,
    #[arg(long)]
    ssh_key: Option<String>,
    #[arg(long)]
    ssh_certificate: Option<String>,
}

impl ProfileOptions {
    fn into_patch(self, name: Option<String>, host: Option<String>) -> ProfilePatch {
        ProfilePatch {
            name,
            host,
            port: self.port,
            user: self.user,
            domain: self.domain,
            group: if self.ungrouped {
                Some(String::new())
            } else {
                self.group
            },
            width: self.width,
            height: self.height,
            inherit_resolution: self.inherit_resolution,
            color_depth: self.color_depth,
            scale_percent: self.scale,
            clipboard: self.clipboard,
            drives: self.drives,
            printers: self.printers,
            smart_cards: self.smart_cards,
            ssh_port: self.ssh_port,
            ssh_user: self.ssh_user,
            ssh_key: self.ssh_key,
            ssh_certificate: self.ssh_certificate,
        }
    }
}

#[derive(Args)]
pub(crate) struct CredentialOptions {
    /// Read the RDP password from piped standard input.
    #[arg(long, conflicts_with_all = ["clear_password", "ssh_password_stdin"])]
    password_stdin: bool,
    /// Clear the saved RDP password.
    #[arg(long)]
    clear_password: bool,
    /// Read the SSH password from piped standard input.
    #[arg(long, conflicts_with = "clear_ssh_password")]
    ssh_password_stdin: bool,
    /// Clear the saved SSH password.
    #[arg(long)]
    clear_ssh_password: bool,
}

impl CredentialOptions {
    fn into_edits(self) -> Result<(Option<CredentialEdit>, Option<CredentialEdit>), &'static str> {
        Ok((
            credential_edit(self.password_stdin, self.clear_password)?,
            credential_edit(self.ssh_password_stdin, self.clear_ssh_password)?,
        ))
    }
}

fn credential_edit(read_stdin: bool, clear: bool) -> Result<Option<CredentialEdit>, &'static str> {
    if read_stdin {
        let secret = read_credential()?;
        Ok(Some(CredentialEdit::Set { secret }))
    } else {
        Ok(clear.then_some(CredentialEdit::Clear))
    }
}

fn read_credential() -> Result<ConnectionSecret, &'static str> {
    let mut pipe = stdin_pipe(&io::stdin())?;
    let mut bytes = Zeroizing::new(vec![0; MAX_CREDENTIAL_BYTES + 3]);
    let mut length = 0;
    while length < bytes.len() {
        match pipe.read(&mut bytes[length..]) {
            Ok(0) => break,
            Ok(count) => length += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(CREDENTIAL_READ_ERROR),
        }
    }
    let bytes = &bytes[..length];
    let bytes = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    if bytes.is_empty() || bytes.len() > MAX_CREDENTIAL_BYTES {
        return Err("The credential must contain 1 to 4096 bytes.");
    }
    let secret = std::str::from_utf8(bytes).map_err(|_| "The credential must use UTF-8.")?;
    Ok(ConnectionSecret::new(secret.to_owned()))
}

#[cfg(unix)]
fn stdin_pipe(input: &io::Stdin) -> Result<File, &'static str> {
    use std::{
        mem::MaybeUninit,
        os::fd::{AsFd, AsRawFd},
    };

    let descriptor = input.as_fd();
    let mut status = MaybeUninit::<libc::stat>::uninit();
    let is_pipe = unsafe {
        libc::fstat(descriptor.as_raw_fd(), status.as_mut_ptr()) == 0
            && status.assume_init().st_mode & libc::S_IFMT == libc::S_IFIFO
    };
    if !is_pipe {
        return Err(CREDENTIAL_PIPE_ERROR);
    }
    descriptor
        .try_clone_to_owned()
        .map(File::from)
        .map_err(|_| CREDENTIAL_READ_ERROR)
}

#[cfg(windows)]
fn stdin_pipe(input: &io::Stdin) -> Result<File, &'static str> {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};

    if unsafe { GetFileType(input.as_raw_handle()) } != FILE_TYPE_PIPE {
        return Err(CREDENTIAL_PIPE_ERROR);
    }
    input
        .as_handle()
        .try_clone_to_owned()
        .map(File::from)
        .map_err(|_| CREDENTIAL_READ_ERROR)
}
