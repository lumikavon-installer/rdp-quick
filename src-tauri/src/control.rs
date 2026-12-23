use crate::{AppState, hide_main, report, show, toggle_main, window_visible};
use rdp_quick_cli::{self as ipc, Command};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

mod management;

pub fn start(app: &AppHandle, directory: &Path) {
    let desktop = app.clone();
    let handler = Arc::new(move |command| execute(&desktop, command));
    match ipc::start(directory, handler) {
        Ok(server) => {
            app.manage(server);
        }
        Err(error) => report(app, format!("本机命令接口不可用（{error}）。")),
    }
}

fn on_window(
    app: &AppHandle,
    action: impl FnOnce(&AppHandle) -> Result<Value, String> + Send + 'static,
) -> Result<Value, String> {
    let desktop = app.clone();
    let timeout = Duration::from_secs(8);
    let deadline = Instant::now() + timeout;
    let (sender, response) = mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        if Instant::now() < deadline {
            let _ = sender.send(action(&desktop));
        }
    })
    .map_err(|_| "CONTROL_WINDOW_UNAVAILABLE".to_string())?;
    response
        .recv_timeout(timeout)
        .map_err(|_| "CONTROL_TIMEOUT".to_string())?
}

fn request_embedded(app: &AppHandle, id: &str) -> Result<(), String> {
    show(app).map_err(|_| "CONTROL_WINDOW_UNAVAILABLE")?;
    app.emit_to("main", "rdp-request-embedded", id)
        .map_err(|_| "CONTROL_WINDOW_UNAVAILABLE".into())
}

fn execute(app: &AppHandle, command: Command) -> Result<Value, String> {
    match command {
        Command::Show => on_window(app, |app| {
            show(app).map_err(|_| "CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(json!({"visible": true}))
        }),
        Command::Hide => on_window(app, |app| {
            hide_main(app).map_err(|_| "CONTROL_TRAY_UNAVAILABLE")?;
            Ok(json!({"visible": false}))
        }),
        Command::Toggle => on_window(app, |app| {
            let visible = toggle_main(app).map_err(|_| "CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(json!({"visible": visible}))
        }),
        Command::Status => on_window(app, |app| {
            let state = app.state::<AppState>();
            let window = app
                .get_webview_window("main")
                .ok_or("CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(
                json!({"app": state.app_name, "visible": window_visible(&window), "tray_ready": state.tray_ready}),
            )
        }),
        Command::List => {
            let state = app.state::<AppState>();
            let config = state
                .config
                .lock()
                .map_err(|_| "CONTROL_SETTINGS_UNAVAILABLE")?;
            let connections: Vec<_> = config
                .profiles
                .iter()
                .map(|profile| {
                    json!({
                        "id": profile.id, "name": profile.name, "host": profile.host,
                        "port": profile.port, "group_id": profile.group_id,
                    })
                })
                .collect();
            Ok(json!({"connections": connections, "default_id": config.default_id}))
        }
        Command::Connect { id } => on_window(app, move |app| {
            let profile = {
                let state = app.state::<AppState>();
                let config = state
                    .config
                    .lock()
                    .map_err(|_| "CONTROL_SETTINGS_UNAVAILABLE")?;
                management::select_profile(&config, id.as_deref())
                    .map_err(|error| match error {
                        management::LookupError::Missing => ipc::CONNECTION_NOT_FOUND,
                        management::LookupError::Ambiguous => ipc::CONNECTION_AMBIGUOUS,
                    })?
                    .id
                    .clone()
            };
            request_embedded(app, &profile)?;
            Ok(json!({"requested": profile}))
        }),
        Command::Manage { operation } => management::execute(app, operation),
    }
}
