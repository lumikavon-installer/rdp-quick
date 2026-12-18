use std::{path::PathBuf, sync::Arc};

use ai_config_sync::{ConfigAdapter, SyncHandle, SyncOptions};
use rdp_quick_core::{Advanced, Engine, Profile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, Config, Group, ViewMode, commit_config};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableConfig {
    groups: Vec<PortableGroup>,
    profiles: Vec<PortableProfile>,
    default_id: Option<String>,
    view_mode: ViewMode,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableGroup {
    id: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableProfile {
    id: String,
    group_id: Option<String>,
    name: String,
    host: String,
    port: u16,
    user: String,
    domain: String,
    width: Option<u16>,
    height: Option<u16>,
    fullscreen: bool,
    multimon: bool,
    engine: Engine,
    advanced: PortableAdvanced,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableAdvanced {
    terminal: bool,
    show_after_login: bool,
    true_color: bool,
    lan_profile: bool,
    throughput_optimized: bool,
    avc444: bool,
    av1: bool,
    font_antialias: bool,
    audio_capture: bool,
}

fn export(config: &Config) -> Result<Value, String> {
    let portable = PortableConfig {
        groups: config
            .groups
            .iter()
            .map(|group| PortableGroup {
                id: group.id.clone(),
                name: group.name.clone(),
            })
            .collect(),
        profiles: config
            .profiles
            .iter()
            .map(|profile| PortableProfile {
                id: profile.id.clone(),
                group_id: profile.group_id.clone(),
                name: profile.name.clone(),
                host: profile.host.clone(),
                port: profile.port,
                user: profile.user.clone(),
                domain: profile.domain.clone(),
                width: profile.width,
                height: profile.height,
                fullscreen: profile.fullscreen,
                multimon: profile.multimon,
                engine: profile.engine,
                advanced: PortableAdvanced {
                    terminal: profile.advanced.terminal,
                    show_after_login: profile.advanced.show_after_login,
                    true_color: profile.advanced.true_color,
                    lan_profile: profile.advanced.lan_profile,
                    throughput_optimized: profile.advanced.throughput_optimized,
                    avc444: profile.advanced.avc444,
                    av1: profile.advanced.av1,
                    font_antialias: profile.advanced.font_antialias,
                    audio_capture: profile.advanced.audio_capture,
                },
            })
            .collect(),
        default_id: config.default_id.clone(),
        view_mode: config.view_mode,
    };
    serde_json::to_value(portable).map_err(|_| "SYNC_CONFIG".into())
}

fn merge(config: &Config, value: Value, expected_sha256: &str) -> Result<Config, String> {
    if ai_config_sync::digest(&export(config)?)? != expected_sha256 {
        return Err("SYNC_LOCAL_CHANGED".into());
    }
    let portable: PortableConfig = serde_json::from_value(value).map_err(|_| "SYNC_CONFIG")?;
    let mut merged = config.clone();
    merged.groups = portable
        .groups
        .into_iter()
        .map(|group| Group {
            id: group.id,
            name: group.name,
        })
        .collect();
    merged.profiles = portable
        .profiles
        .into_iter()
        .map(|profile| Profile {
            id: profile.id,
            group_id: profile.group_id,
            name: profile.name,
            host: profile.host,
            port: profile.port,
            user: profile.user,
            domain: profile.domain,
            width: profile.width,
            height: profile.height,
            fullscreen: profile.fullscreen,
            multimon: profile.multimon,
            engine: profile.engine,
            advanced: Advanced {
                terminal: profile.advanced.terminal,
                show_after_login: profile.advanced.show_after_login,
                true_color: profile.advanced.true_color,
                lan_profile: profile.advanced.lan_profile,
                throughput_optimized: profile.advanced.throughput_optimized,
                avc444: profile.advanced.avc444,
                av1: profile.advanced.av1,
                font_antialias: profile.advanced.font_antialias,
                audio_capture: profile.advanced.audio_capture,
            },
        })
        .collect();
    merged.default_id = portable.default_id;
    merged.view_mode = portable.view_mode;
    Ok(merged)
}

struct Adapter(AppHandle);

impl ConfigAdapter for Adapter {
    fn read(&self) -> Result<Value, String> {
        let state = self.0.try_state::<AppState>().ok_or("SYNC_CONFIG")?;
        if state.config_error.is_some() {
            return Err("SYNC_CONFIG".into());
        }
        let config = state.config.lock().map_err(|_| "SYNC_CONFIG")?;
        export(&config)
    }

    fn apply(&self, value: Value, expected_sha256: &str) -> Result<(), String> {
        let state = self.0.try_state::<AppState>().ok_or("SYNC_CONFIG")?;
        if state.config_error.is_some() {
            return Err("SYNC_CONFIG".into());
        }
        let mut current = state.config.lock().map_err(|_| "SYNC_CONFIG")?;
        let merged = merge(&current, value, expected_sha256)?;
        commit_config(&self.0, &state, &mut current, merged, Vec::new())
            .map_err(|_| "SYNC_CONFIG")?;
        drop(current);
        let _ = self.0.emit("rdp-config-updated", ());
        Ok(())
    }
}

struct SyncState {
    handle: Option<SyncHandle>,
    error: String,
}

fn fixed_error(error: &str) -> String {
    match error {
        "SYNC_LOCAL_CHANGED"
        | "SYNC_CONFIG"
        | "AGENT_UNAVAILABLE"
        | "AGENT_PROTOCOL"
        | "SYNC_BUSY"
        | "SYNC_FILE_TOO_LARGE"
        | "SYNC_CALLBACK"
        | "SYNC_APPLICATION_OFFLINE"
        | "SYNC_FAILED"
        | "SYNC_VAULT"
        | "SYNC_SETTINGS"
        | "SYNC_DISABLED"
        | "SYNC_NOT_CONFIGURED"
        | "SYNC_ITEM_MISSING"
        | "SYNC_AUTH"
        | "SYNC_NETWORK"
        | "SYNC_CONFLICT"
        | "SYNC_DECRYPT"
        | "UNAUTHORIZED"
        | "AGENT_TOKEN"
        | "SYNC_APPLICATION"
        | "SYNC_INTERFACE"
        | "SYNC_REPOSITORY"
        | "SYNC_GIT" => error.into(),
        _ => "SYNC_FAILED".into(),
    }
}

pub fn start(app: &AppHandle, state_dir: PathBuf) {
    let result = ai_config_sync::start(
        SyncOptions {
            app_id: "rdp-quick".into(),
            app_name: "RDP快速连接".into(),
            config_id: "connections".into(),
            label: "RDP连接".into(),
            state_dir,
        },
        Arc::new(Adapter(app.clone())),
    );
    let (handle, error) = match result {
        Ok(handle) => (Some(handle), String::new()),
        Err(error) => (None, fixed_error(&error)),
    };
    app.manage(SyncState { handle, error });
}

pub fn local_changed(app: &AppHandle) {
    let handle = app
        .try_state::<SyncState>()
        .and_then(|state| state.handle.clone());
    if let Some(handle) = handle {
        tauri::async_runtime::spawn_blocking(move || {
            let _ = handle.local_changed();
        });
    }
}

fn sync_handle(app: &AppHandle) -> Result<SyncHandle, String> {
    let state = app.try_state::<SyncState>().ok_or("SYNC_CONFIG")?;
    state.handle.clone().ok_or_else(|| state.error.clone())
}

#[tauri::command]
pub async fn rdp_sync_status(app: AppHandle) -> Result<Value, String> {
    let handle = match sync_handle(&app) {
        Ok(handle) => handle,
        Err(error) => {
            return Ok(json!({
                "registered": false, "enabled": false, "auto_sync": false,
                "manager_auto_sync": false, "last_synced_at": null,
                "error_code": fixed_error(&error), "running": false,
            }));
        }
    };
    tauri::async_runtime::spawn_blocking(move || {
        handle.status().map_err(|error| fixed_error(&error))
    })
    .await
    .map_err(|_| "SYNC_FAILED".to_string())?
}

#[tauri::command]
pub async fn rdp_sync_now(app: AppHandle) -> Result<Value, String> {
    let handle = sync_handle(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        handle.sync_now().map_err(|error| fixed_error(&error))
    })
    .await
    .map_err(|_| "SYNC_FAILED".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_config_preserves_local_fields_and_rejects_stale_edits() {
        let mut config = Config::default();
        config.close_to_tray = false;
        config.minimize_to_tray = true;
        config.silent_start = false;
        config.open_shortcut = "Ctrl+Shift+K".into();
        let original = export(&config).unwrap();
        assert_eq!(original.as_object().unwrap().len(), 4);
        let digest = ai_config_sync::digest(&original).unwrap();
        let mut incoming = original.clone();
        incoming["groups"] = json!([{ "id": "work", "name": "Work" }]);
        incoming["view_mode"] = json!("grid");
        let merged = merge(&config, incoming.clone(), &digest)
            .unwrap()
            .checked()
            .unwrap();
        assert!(!merged.close_to_tray);
        assert!(merged.minimize_to_tray);
        assert!(!merged.silent_start);
        assert_eq!(merged.open_shortcut, "Ctrl+Shift+K");
        assert_eq!(export(&merged).unwrap(), incoming);
        assert!(
            matches!(merge(&merged, original, &digest), Err(error) if error == "SYNC_LOCAL_CHANGED")
        );
    }

    #[test]
    fn rejects_unrecognized_or_invalid_portable_values() {
        let config = Config::default();
        let value = export(&config).unwrap();
        let digest = ai_config_sync::digest(&value).unwrap();
        let mut unknown = value.clone();
        unknown["open_shortcut"] = json!("Ctrl+Alt+F10");
        assert!(merge(&config, unknown, &digest).is_err());
        let mut invalid = value;
        invalid["default_id"] = json!("missing");
        assert!(merge(&config, invalid, &digest).unwrap().checked().is_err());
    }

    #[test]
    fn portable_profile_round_trips_and_rejects_extra_fields() {
        let mut config = Config::default();
        config.profiles.push(
            serde_json::from_value(json!({
                "id": "office", "group_id": null, "name": "Office", "host": "office.example",
                "port": 3389, "user": "alice", "domain": "example", "width": 1920,
                "height": 1080, "fullscreen": false, "multimon": false, "engine": "activex",
                "advanced": {"audio_capture": true}
            }))
            .unwrap(),
        );
        let value = export(&config).unwrap();
        let digest = ai_config_sync::digest(&value).unwrap();
        assert_eq!(
            export(&merge(&config, value.clone(), &digest).unwrap()).unwrap(),
            value
        );
        let mut unknown_profile = value.clone();
        unknown_profile["profiles"][0]["unexpected"] = json!("secret");
        assert!(merge(&config, unknown_profile, &digest).is_err());
        let mut unknown_advanced = value;
        unknown_advanced["profiles"][0]["advanced"]["local_path"] = json!("local");
        assert!(merge(&config, unknown_advanced, &digest).is_err());
    }
}
