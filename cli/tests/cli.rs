use rdp_quick_cli::{
    Command, ConnectionClient, ConnectionSecret, CredentialEdit, Management, ProfilePatch, start,
};
use serde_json::json;
use std::{
    io::Write,
    process::{Command as Process, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

#[test]
fn executable_calls_running_server_and_reports_absence() {
    let directory = tempfile::tempdir().unwrap();
    let binary = env!("CARGO_BIN_EXE_rdp-quick-cli");
    let server = start(
        directory.path(),
        Arc::new(|command| match command {
            Command::Connect { id } => Ok(json!({"id": id})),
            _ => Err("private failure detail".into()),
        }),
    )
    .unwrap();
    let output = Process::new(binary)
        .env("RDP_QUICK_STATE_DIR", directory.path())
        .args(["connect", "example"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        json!({"id": "example"})
    );
    let output = Process::new(binary)
        .env("RDP_QUICK_STATE_DIR", directory.path())
        .arg("status")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("private failure detail"));
    drop(server);
    let output = Process::new(binary)
        .env("RDP_QUICK_STATE_DIR", directory.path())
        .arg("status")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not running"));
}

fn run(state_dir: &std::path::Path, args: &[&str]) -> Output {
    Process::new(env!("CARGO_BIN_EXE_rdp-quick-cli"))
        .env("RDP_QUICK_STATE_DIR", state_dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn management_arguments_reach_the_private_server() {
    let directory = tempfile::tempdir().unwrap();
    let (sender, receiver) = mpsc::channel();
    let _server = start(
        directory.path(),
        Arc::new(move |command| {
            sender.send(command).unwrap();
            Ok(json!({"result": "fixture"}))
        }),
    )
    .unwrap();

    let cases: Vec<(Vec<&str>, Command)> = vec![
        (
            vec!["group", "list"],
            Command::Manage {
                operation: Management::Groups,
            },
        ),
        (
            vec!["group", "add", "Work"],
            Command::Manage {
                operation: Management::GroupAdd {
                    name: "Work".into(),
                },
            },
        ),
        (
            vec!["group", "rename", "Work", "Office"],
            Command::Manage {
                operation: Management::GroupRename {
                    group: "Work".into(),
                    name: "Office".into(),
                },
            },
        ),
        (
            vec!["group", "delete", "Office"],
            Command::Manage {
                operation: Management::GroupDelete {
                    group: "Office".into(),
                },
            },
        ),
        (
            vec!["connection", "list", "--group", "Work"],
            Command::Manage {
                operation: Management::Connections {
                    group: Some("Work".into()),
                },
            },
        ),
        (
            vec!["connection", "show", "Desk"],
            Command::Manage {
                operation: Management::ConnectionShow {
                    selector: "Desk".into(),
                },
            },
        ),
        (
            vec!["connection", "delete", "Desk"],
            Command::Manage {
                operation: Management::ConnectionDelete {
                    selector: "Desk".into(),
                },
            },
        ),
        (
            vec![
                "connection",
                "add",
                "Desk",
                "example.test",
                "--port",
                "3390",
                "--group",
                "Work",
                "--color-depth",
                "24",
                "--ssh-port",
                "2222",
            ],
            Command::Manage {
                operation: Management::ConnectionAdd {
                    settings: ProfilePatch {
                        name: Some("Desk".into()),
                        host: Some("example.test".into()),
                        port: Some(3390),
                        group: Some("Work".into()),
                        color_depth: Some(24),
                        ssh_port: Some(2222),
                        ..Default::default()
                    },
                    rdp_credential: None,
                    ssh_credential: None,
                },
            },
        ),
        (
            vec![
                "connection",
                "edit",
                "Desk",
                "--host",
                "new.example.test",
                "--port",
                "3391",
            ],
            Command::Manage {
                operation: Management::ConnectionEdit {
                    selector: "Desk".into(),
                    settings: ProfilePatch {
                        host: Some("new.example.test".into()),
                        port: Some(3391),
                        ..Default::default()
                    },
                    rdp_credential: None,
                    ssh_credential: None,
                },
            },
        ),
        (
            vec!["connection", "move", "Desk", "Work"],
            Command::Manage {
                operation: Management::ConnectionMove {
                    selector: "Desk".into(),
                    group: Some("Work".into()),
                },
            },
        ),
        (
            vec!["connection", "move", "Desk", "--ungrouped"],
            Command::Manage {
                operation: Management::ConnectionMove {
                    selector: "Desk".into(),
                    group: None,
                },
            },
        ),
        (
            vec!["connection", "default", "Desk"],
            Command::Manage {
                operation: Management::SetDefault {
                    selector: Some("Desk".into()),
                },
            },
        ),
        (
            vec!["connection", "default", "--clear"],
            Command::Manage {
                operation: Management::SetDefault { selector: None },
            },
        ),
        (vec!["connect"], Command::Connect { id: None }),
        (
            vec!["connect", "Desk"],
            Command::Connect {
                id: Some("Desk".into()),
            },
        ),
        (
            vec!["connect", "Desk", "--via", "ssh"],
            Command::Manage {
                operation: Management::Open {
                    selector: Some("Desk".into()),
                    via: ConnectionClient::Ssh,
                },
            },
        ),
        (
            vec!["connect", "--via", "mstsc"],
            Command::Manage {
                operation: Management::Open {
                    selector: None,
                    via: ConnectionClient::Mstsc,
                },
            },
        ),
        (
            vec!["connect", "Desk", "--via", "rdp"],
            Command::Connect {
                id: Some("Desk".into()),
            },
        ),
    ];

    for (args, expected) in cases {
        let output = run(directory.path(), &args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            json!({"result": "fixture"})
        );
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
            expected,
            "{args:?}"
        );
    }
}

#[test]
fn invalid_arguments_exit_before_contacting_the_server() {
    let directory = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let server_calls = calls.clone();
    let _server = start(
        directory.path(),
        Arc::new(move |_| {
            server_calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!(null))
        }),
    )
    .unwrap();

    for args in [
        vec!["group", "add"],
        vec!["connection", "add", "Desk", "host", "--port", "65536"],
        vec!["connection", "edit", "Desk", "--unknown"],
        vec!["connection", "move", "Desk", "Work", "--ungrouped"],
        vec!["connection", "default", "Desk", "--clear"],
        vec!["connect", "Desk", "--via", "invalid"],
    ] {
        let output = run(directory.path(), &args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn management_failure_after_a_slow_operation_displays_the_safe_error() {
    let directory = tempfile::tempdir().unwrap();
    let _server = start(
        directory.path(),
        Arc::new(|command| match command {
            Command::Manage {
                operation: Management::GroupDelete { .. },
            } => {
                std::thread::sleep(Duration::from_millis(2100));
                Err("group not found".into())
            }
            Command::Connect { .. } => Err(rdp_quick_cli::CONNECTION_AMBIGUOUS.into()),
            _ => panic!("unexpected command"),
        }),
    )
    .unwrap();
    let output = run(directory.path(), &["group", "delete", "Office"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("group not found"));

    let output = run(directory.path(), &["connect", "Office"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Use a connection ID"));
}

#[test]
fn credential_is_read_from_stdin_and_not_printed() {
    let directory = tempfile::tempdir().unwrap();
    let (sender, receiver) = mpsc::channel();
    let _server = start(
        directory.path(),
        Arc::new(move |command| {
            sender.send(command).unwrap();
            Ok(json!({"result": "saved"}))
        }),
    )
    .unwrap();
    let secret = "fixture-only-secret";
    let args = [
        "connection",
        "add",
        "Desk",
        "example.test",
        concat!("--", "pass", "word", "-stdin"),
    ];
    assert!(args.iter().all(|argument| !argument.contains(secret)));
    let mut child = Process::new(env!("CARGO_BIN_EXE_rdp-quick-cli"))
        .env("RDP_QUICK_STATE_DIR", directory.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{secret}\n").as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
    assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        json!({"result": "saved"})
    );
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(2)).unwrap(),
        Command::Manage {
            operation: Management::ConnectionAdd {
                settings: ProfilePatch {
                    name: Some("Desk".into()),
                    host: Some("example.test".into()),
                    ..Default::default()
                },
                rdp_credential: Some(CredentialEdit::Set {
                    secret: ConnectionSecret::new(secret.into())
                }),
                ssh_credential: None,
            }
        }
    );
}
