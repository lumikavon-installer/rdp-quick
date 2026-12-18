use crate::{AppState, hide_main, report, show, toggle_main, window_visible};
use rdp_quick_cli::{self as ipc, Command};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

pub fn start(app: &AppHandle, directory: &Path) {
    let desktop = app.clone();
    let handler = Arc::new(move |command| {
        let app = desktop.clone();
        let timeout = Duration::from_secs(8);
        let deadline = Instant::now() + timeout;
        let (sender, response) = mpsc::sync_channel(1);
        desktop
            .run_on_main_thread(move || {
                if Instant::now() < deadline {
                    let _ = sender.send(execute(&app, command));
                }
            })
            .map_err(|_| "CONTROL_WINDOW_UNAVAILABLE".to_string())?;
        response
            .recv_timeout(timeout)
            .map_err(|_| "CONTROL_TIMEOUT".to_string())?
    });
    match ipc::start(directory, handler) {
        Ok(server) => {
            app.manage(server);
        }
        Err(error) => report(app, format!("本机命令接口不可用（{error}）。")),
    }
}

fn execute(app: &AppHandle, command: Command) -> Result<Value, String> {
    let state = app.state::<AppState>();
    match command {
        Command::Show => {
            show(app);
            Ok(json!({"visible": true}))
        }
        Command::Hide => {
            hide_main(app).map_err(|_| "CONTROL_TRAY_UNAVAILABLE")?;
            Ok(json!({"visible": false}))
        }
        Command::Toggle => {
            let visible = toggle_main(app).map_err(|_| "CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(json!({"visible": visible}))
        }
        Command::Status => {
            let window = app
                .get_webview_window("main")
                .ok_or("CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(
                json!({"app": state.app_name, "visible": window_visible(&window), "tray_ready": state.tray_ready}),
            )
        }
        Command::List => {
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
        Command::Connect { id } => {
            let profile = {
                let config = state
                    .config
                    .lock()
                    .map_err(|_| "CONTROL_SETTINGS_UNAVAILABLE")?;
                id.as_ref()
                    .or(config.default_id.as_ref())
                    .and_then(|id| config.profiles.iter().find(|profile| profile.id == *id))
                    .map(|profile| profile.id.clone())
                    .ok_or("CONTROL_CONNECTION_NOT_FOUND")?
            };
            show(app);
            app.emit_to("main", "rdp-request-embedded", &profile)
                .map_err(|_| "CONTROL_WINDOW_UNAVAILABLE")?;
            Ok(json!({"requested": profile}))
        }
    }
}
