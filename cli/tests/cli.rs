use rdp_quick_cli::{Command, start};
use serde_json::json;
use std::{process::Command as Process, sync::Arc};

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
