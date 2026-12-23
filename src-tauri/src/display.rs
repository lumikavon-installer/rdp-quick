use crate::{
    AppState, Bounds, Config, activex, commit_config, embedded_parent, remove_context_menu, show,
    sync, valid_id, valid_text,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const DETACHED_PREFIX: &str = "rdp-session-";
const MIN_DESKTOP_SIZE: u32 = 200;
const MAX_DESKTOP_SIZE: u32 = 8192;

pub fn detached_id(label: &str) -> Option<&str> {
    label
        .strip_prefix(DETACHED_PREFIX)
        .filter(|id| valid_id(id))
}

fn main_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    app.get_webview_window("main")
        .ok_or("主窗口不可用。".into())
}

fn detached_label(id: &str) -> String {
    format!("{DETACHED_PREFIX}{id}")
}

fn window_error(error: tauri::Error) -> String {
    error.to_string()
}

fn client_bounds(bounds: Bounds, width: u32, height: u32) -> Option<Bounds> {
    let x = i64::from(bounds.x).max(0);
    let y = i64::from(bounds.y).max(0);
    let right = (i64::from(bounds.x) + i64::from(bounds.width)).min(i64::from(width));
    let bottom = (i64::from(bounds.y) + i64::from(bounds.height)).min(i64::from(height));
    (right > x && bottom > y).then(|| Bounds {
        x: x as i32,
        y: y as i32,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    })
}

pub fn clip_to_client(
    window: &WebviewWindow,
    bounds: Option<Bounds>,
) -> Result<Option<Bounds>, String> {
    let Some(bounds) = bounds else {
        return Ok(None);
    };
    let client = window.inner_size().map_err(window_error)?;
    Ok(client_bounds(bounds, client.width, client.height))
}

async fn on_window_thread<T: Send + 'static>(
    app: &AppHandle,
    action: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (result, mut receiver) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        let _ = result.try_send(action());
    })
    .map_err(window_error)?;
    receiver.recv().await.ok_or("窗口线程不可用。")?
}

#[derive(Clone, Serialize)]
struct SessionLocation<'a> {
    id: &'a str,
    detached: bool,
}

fn emit_location(app: &AppHandle, id: &str, detached: bool) {
    let _ = app.emit_to(
        "main",
        "rdp-session-location",
        SessionLocation { id, detached },
    );
}

fn activate(window: &WebviewWindow) -> Result<(), String> {
    window.show().map_err(window_error)?;
    if window.is_minimized().map_err(window_error)? {
        window.unminimize().map_err(window_error)?;
    }
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
pub async fn detach_embedded(
    window: WebviewWindow,
    id: String,
    name: String,
) -> Result<(), String> {
    if window.label() != "main" || !valid_id(&id) || !valid_text(&name, 80) {
        return Err("分离会话的窗口或连接参数无效。".into());
    }
    let app = window.app_handle().clone();
    let label = detached_label(&id);
    if let Some(detached) = app.get_webview_window(&label) {
        return activate(&detached);
    }

    // Creating WebView2 from a synchronous Windows command can deadlock.
    let detached = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("detached.html".into()))
        .title(name)
        .inner_size(1000.0, 720.0)
        .min_inner_size(450.0, 320.0)
        .visible(false)
        .build()
        .map_err(window_error)?;
    let destination = detached.clone();
    let events = app.clone();
    let result = on_window_thread(&app, move || {
        let parent = embedded_parent(&window)?;
        activex::relocate(parent, &id, embedded_parent(&destination)?)?;
        remove_context_menu(&destination);
        if let Err(error) = activate(&destination) {
            activex::relocate(parent, &id, parent)?;
            emit_location(&events, &id, false);
            return Err(error);
        }
        emit_location(&events, &id, true);
        let _ = events.emit_to(destination.label(), "rdp-detached-ready", ());
        Ok(())
    })
    .await;
    if result.is_err() {
        let _ = detached.close();
    }
    result
}

#[tauri::command]
pub fn reattach_embedded(window: WebviewWindow, id: Option<String>) -> Result<(), String> {
    let destination = if window.label() == "main" {
        let id = id.filter(|id| valid_id(id)).ok_or("连接 ID 无效。")?;
        window
            .app_handle()
            .get_webview_window(&detached_label(&id))
            .ok_or("会话已经嵌回主窗口。")?
    } else if detached_id(window.label()).is_some() {
        window
    } else {
        return Err("此窗口无法嵌回会话。".into());
    };
    destination.close().map_err(window_error)
}

// Closing a separate window returns the live control before Windows destroys its children.
pub fn return_session(app: &AppHandle, label: &str, id: &str) -> Result<(), String> {
    let Some(main) = app.get_webview_window("main") else {
        return Ok(());
    };
    let parent = embedded_parent(&main)?;
    let Some(detached) = app.get_webview_window(label) else {
        return Ok(());
    };
    let destination = embedded_parent(&detached)?;
    if activex::presentation_parent(parent, id).ok() == Some(destination) {
        activex::relocate(parent, id, parent)?;
        emit_location(app, id, false);
        let _ = show(app);
    }
    Ok(())
}

pub fn close_detached(app: &AppHandle, id: &str) {
    if let Some(window) = app.get_webview_window(&detached_label(id)) {
        let _ = window.destroy();
    }
}

pub fn close_all_detached(app: &AppHandle) {
    for (label, window) in app.webview_windows() {
        if detached_id(&label).is_some() {
            let _ = window.destroy();
        }
    }
}

#[derive(Serialize)]
pub struct DetachedStatus {
    name: String,
    ready: bool,
    fullscreen: bool,
    state: &'static str,
}

#[tauri::command]
pub fn detached_status(window: WebviewWindow) -> Result<DetachedStatus, String> {
    let id = detached_id(window.label()).ok_or("此窗口没有分离会话。")?;
    let parent = embedded_parent(&main_window(window.app_handle())?)?;
    let destination = embedded_parent(&window)?;
    let ready = activex::presentation_parent(parent, id).ok() == Some(destination);
    Ok(DetachedStatus {
        name: window.title().map_err(window_error)?,
        ready,
        fullscreen: window.is_fullscreen().map_err(window_error)?,
        state: if ready {
            activex::connection_state(parent, id)?
        } else {
            "connecting"
        },
    })
}

#[tauri::command]
pub fn present_detached(
    window: WebviewWindow,
    bounds: Option<Bounds>,
    overlay: Option<Bounds>,
) -> Result<(), String> {
    let id = detached_id(window.label()).ok_or("此窗口没有分离会话。")?;
    let parent = embedded_parent(&main_window(window.app_handle())?)?;
    let bounds = clip_to_client(&window, bounds)?;
    let overlay = clip_to_client(&window, overlay)?;
    activex::present_detached_with_overlay(parent, id, embedded_parent(&window)?, bounds, overlay)
}

fn requested_session<'a>(
    window: &'a WebviewWindow,
    id: Option<&'a str>,
) -> Result<&'a str, String> {
    if window.label() == "main" {
        id.filter(|id| valid_id(id)).ok_or("连接 ID 无效。".into())
    } else {
        let detached = detached_id(window.label()).ok_or("此窗口没有分离会话。")?;
        if id.is_some_and(|id| id != detached) {
            return Err("此窗口只能使用自己的会话。".into());
        }
        Ok(detached)
    }
}

fn owns_presentation(window: &WebviewWindow, parent: isize, session: &str) -> Result<bool, String> {
    Ok(activex::presentation_parent(parent, session)? == embedded_parent(window)?)
}

fn validate_desktop_size(size: activex::DesktopSize) -> Result<activex::DesktopSize, String> {
    let range = MIN_DESKTOP_SIZE..=MAX_DESKTOP_SIZE;
    if range.contains(&size.width) && range.contains(&size.height) {
        Ok(size)
    } else {
        Err("远程桌面分辨率的宽度和高度必须在 200 到 8192 像素之间。".into())
    }
}

fn reconnect_size(
    bounds: Bounds,
    desktop_size: Option<activex::DesktopSize>,
) -> Result<activex::DesktopSize, String> {
    match desktop_size {
        Some(size) => validate_desktop_size(size),
        None => Ok(activex::DesktopSize {
            width: bounds.width.clamp(MIN_DESKTOP_SIZE, MAX_DESKTOP_SIZE),
            height: bounds.height.clamp(MIN_DESKTOP_SIZE, MAX_DESKTOP_SIZE),
        }),
    }
}

#[tauri::command]
pub fn rdp_reconnect(
    window: WebviewWindow,
    id: Option<String>,
    bounds: Bounds,
    desktop_size: Option<activex::DesktopSize>,
) -> Result<activex::DesktopSize, String> {
    let session = requested_session(&window, id.as_deref())?;
    let parent = embedded_parent(&main_window(window.app_handle())?)?;
    let bounds = clip_to_client(&window, Some(bounds))?.ok_or("远程桌面区域不可用。")?;
    let desktop_size = reconnect_size(bounds, desktop_size)?;
    activex::reconnect(
        parent,
        session,
        embedded_parent(&window)?,
        bounds,
        desktop_size,
    )
}

fn config_with_saved_resolution(
    current: &Config,
    session: &str,
    width: u16,
    height: u16,
) -> Option<Config> {
    let dimensions = (Some(width), Some(height));
    let index = current.profiles.iter().position(|profile| {
        profile.id == session && (profile.width, profile.height) != dimensions
    })?;
    let mut config = current.clone();
    let profile = &mut config.profiles[index];
    (profile.width, profile.height) = dimensions;
    Some(config)
}

#[tauri::command]
pub fn rdp_save_resolution(
    window: WebviewWindow,
    id: Option<String>,
    desktop_size: activex::DesktopSize,
    state: State<AppState>,
) -> Result<(), String> {
    let session = requested_session(&window, id.as_deref())?;
    let app = window.app_handle();
    let parent = embedded_parent(&main_window(app)?)?;
    if !owns_presentation(&window, parent, session)? {
        return Err("此窗口只能保存自己的会话分辨率。".into());
    }
    let size = validate_desktop_size(desktop_size)?;
    {
        let mut current = state.config.lock().map_err(|_| "配置暂不可用。")?;
        let Some(config) =
            config_with_saved_resolution(&current, session, size.width as u16, size.height as u16)
        else {
            return Ok(());
        };
        commit_config(app, &state, &mut current, config, Vec::new())?;
    }
    sync::local_changed(app);
    let _ = app.emit("rdp-config-updated", ());
    Ok(())
}

#[tauri::command]
pub fn rdp_desktop_size(
    window: WebviewWindow,
    id: Option<String>,
) -> Result<Option<activex::DesktopSize>, String> {
    let session = requested_session(&window, id.as_deref())?;
    let parent = embedded_parent(&main_window(window.app_handle())?)?;
    if !owns_presentation(&window, parent, session)?
        || activex::connection_state(parent, session)? != "connected"
    {
        return Ok(None);
    }
    activex::desktop_size(parent, session).map(Some)
}

#[tauri::command]
pub fn rdp_fullscreen(window: WebviewWindow, fullscreen: bool) -> Result<bool, String> {
    if window.label() != "main" && detached_id(window.label()).is_none() {
        return Err("此窗口不支持 RDP 全屏。".into());
    }
    window.set_fullscreen(fullscreen).map_err(window_error)?;
    Ok(fullscreen)
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn fullscreen_uses_client_pixels_when_webview_rounds_up() {
        let bounds = Bounds {
            x: 0,
            y: 0,
            width: 2561,
            height: 1601,
        };
        let result = client_bounds(bounds, 2560, 1600).unwrap();
        assert_eq!((result.width, result.height), (2560, 1600));
    }

    #[test]
    fn reconnect_uses_explicit_dimensions_or_clipped_viewport() {
        let bounds = Bounds {
            x: 20,
            y: 10,
            width: 1600,
            height: 1200,
        };
        let bounds = client_bounds(bounds, 1300, 730).unwrap();
        let automatic = reconnect_size(bounds, None).unwrap();
        assert_eq!((automatic.width, automatic.height), (1280, 720));

        let explicit = activex::DesktopSize {
            width: 3840,
            height: 2160,
        };
        let requested = reconnect_size(bounds, Some(explicit)).unwrap();
        assert_eq!((requested.width, requested.height), (3840, 2160));
    }

    #[test]
    fn reconnect_clamps_viewport_dimensions_and_validates_explicit_dimensions() {
        let bounds = Bounds {
            x: 0,
            y: 0,
            width: 199,
            height: 8193,
        };
        let automatic = reconnect_size(bounds, None).unwrap();
        assert_eq!((automatic.width, automatic.height), (200, 8192));

        let explicit = activex::DesktopSize {
            width: 8192,
            height: 200,
        };
        let requested = reconnect_size(bounds, Some(explicit)).unwrap();
        assert_eq!((requested.width, requested.height), (8192, 200));

        for (width, height) in [(199, 720), (8193, 720), (1280, 199), (1280, 8193)] {
            let explicit = activex::DesktopSize { width, height };
            assert!(reconnect_size(bounds, Some(explicit)).is_err());
        }
    }

    #[test]
    fn saves_resolution_only_for_the_matching_saved_profile() {
        let mut current: Config = serde_json::from_value(serde_json::json!({
            "profiles": [{
                "id": "office", "name": "Office", "host": "office.example", "port": 3389,
                "user": "operator", "domain": "work", "width": null, "height": 768,
                "fullscreen": false, "multimon": false, "engine": "activex", "advanced": {}
            }]
        }))
        .unwrap();
        let mut other = current.profiles[0].clone();
        other.id = "other".into();
        current.profiles.push(other);

        let updated = config_with_saved_resolution(&current, "office", 1600, 900).unwrap();
        let mut expected = serde_json::to_value(&current).unwrap();
        expected["profiles"][0]["width"] = 1600.into();
        expected["profiles"][0]["height"] = 900.into();
        assert_eq!(serde_json::to_value(&updated).unwrap(), expected);
        assert!(config_with_saved_resolution(&updated, "office", 1600, 900).is_none());
        assert!(config_with_saved_resolution(&current, "transient", 1600, 900).is_none());
    }
}
