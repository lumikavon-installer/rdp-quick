use rdp_quick_core::Profile;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, os::windows::ffi::OsStrExt, rc::Rc};
use zeroize::Zeroizing;

#[derive(serde::Deserialize, Clone, Copy)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(serde::Deserialize, serde::Serialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct DesktopSize {
    pub width: u32,
    pub height: u32,
}

enum ReconnectCredential {
    Saved(Profile),
    OneTime(Zeroizing<Vec<u16>>),
}

struct Session {
    host: *mut c_void,
    reconnect_credential: Rc<ReconnectCredential>,
    display_parent: isize,
    bounds: Option<Bounds>,
    overlay: Option<Bounds>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<(isize, String), Session>> = RefCell::new(HashMap::new());
}

unsafe extern "C" {
    fn rdp_host_create(
        parent: isize,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        server: *const u16,
        port: u16,
        user: *const u16,
        domain: *const u16,
        password: *const u16,
        desktop_width: i32,
        desktop_height: i32,
        color_depth: u8,
        scale_percent: u16,
        redirect_clipboard: bool,
        redirect_drives: bool,
        redirect_printers: bool,
        redirect_smart_cards: bool,
        host: *mut *mut c_void,
        stage: *mut *const u8,
    ) -> i32;
    fn rdp_host_connect(host: *mut c_void) -> i32;
    fn rdp_host_connection_state(host: *mut c_void, state: *mut i32) -> i32;
    fn rdp_host_desktop_size(host: *mut c_void, width: *mut i32, height: *mut i32) -> i32;
    fn rdp_host_reconnect(
        host: *mut c_void,
        width: u32,
        height: u32,
        credential: *const u16,
        status: *mut i32,
        stage: *mut *const u8,
    ) -> i32;
    fn rdp_host_present(
        host: *mut c_void,
        visible: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn rdp_host_reparent(host: *mut c_void, parent: isize, destination: isize) -> i32;
    fn rdp_host_overlay(
        host: *mut c_void,
        parent: isize,
        enabled: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn rdp_install_cycle_handler(callback: extern "C" fn(i32)) -> i32;
    fn rdp_host_destroy(host: *mut c_void);
    fn rdp_clip_webview(
        parent: isize,
        host: *mut c_void,
        enabled: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> i32;
}

/// Install on the ActiveX UI thread. The callback must return promptly and schedule UI work.
pub fn install_cycle_handler(callback: extern "C" fn(direction: i32)) -> Result<(), String> {
    let code = unsafe { rdp_install_cycle_handler(callback) };
    if code < 0 {
        return Err(error("install connection shortcuts", code));
    }
    Ok(())
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(Some(0))
        .collect()
}

fn wide_credential(value: &str) -> Zeroizing<Vec<u16>> {
    let mut secret = Zeroizing::new(Vec::with_capacity(value.encode_utf16().count() + 1));
    secret.extend(value.encode_utf16());
    secret.push(0);
    secret
}

fn dimensions(bounds: Bounds) -> Result<(i32, i32), String> {
    let width = i32::try_from(bounds.width).map_err(|_| "Invalid RDP view width".to_string())?;
    let height = i32::try_from(bounds.height).map_err(|_| "Invalid RDP view height".to_string())?;
    if width == 0 || height == 0 {
        return Err("RDP view must have nonzero dimensions".into());
    }
    Ok((width, height))
}

fn error(stage: &str, code: i32) -> String {
    format!("RDP ActiveX {stage} failed (0x{:08X})", code as u32)
}

pub fn connect(
    parent: isize,
    profile: &Profile,
    bounds: Bounds,
    password: Option<&str>,
    use_saved_credentials_on_reconnect: bool,
    show_immediately: bool,
) -> Result<(), String> {
    let profile = profile.clone().checked()?;
    if password.is_some_and(|value| !crate::credentials::valid_password(value)) {
        return Err("Invalid RDP password".into());
    }
    let credential = password.map(wide_credential);
    let (width, height) = dimensions(bounds)?;
    if SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .contains_key(&(parent, profile.id.clone()))
    }) {
        return Err("RDP session already exists; disconnect it before reconnecting".into());
    }
    let mut host = std::ptr::null_mut();
    let mut stage = std::ptr::null();
    let advanced = &profile.advanced;
    let code = unsafe {
        rdp_host_create(
            parent,
            bounds.x,
            bounds.y,
            width,
            height,
            wide(&profile.host).as_ptr(),
            profile.port,
            wide(&profile.user).as_ptr(),
            wide(&profile.domain).as_ptr(),
            credential
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
            i32::from(profile.width.unwrap_or(1366)),
            i32::from(profile.height.unwrap_or(768)),
            advanced.color_depth,
            advanced.scale_percent,
            advanced.redirect_clipboard,
            advanced.redirect_drives,
            advanced.redirect_printers,
            advanced.redirect_smart_cards,
            &mut host,
            &mut stage,
        )
    };
    if code < 0 {
        let label = if stage.is_null() {
            "create"
        } else {
            unsafe {
                std::ffi::CStr::from_ptr(stage.cast())
                    .to_str()
                    .unwrap_or("create")
            }
        };
        return Err(error(label, code));
    }
    SESSIONS.with(|sessions| {
        sessions.borrow_mut().insert(
            (parent, profile.id.clone()),
            Session {
                host,
                reconnect_credential: Rc::new(match credential {
                    Some(secret) if !use_saved_credentials_on_reconnect => {
                        ReconnectCredential::OneTime(secret)
                    }
                    // Bind future reads to the endpoint opened by this control.
                    _ => ReconnectCredential::Saved(profile.clone()),
                }),
                display_parent: parent,
                bounds: None,
                overlay: None,
            },
        );
    });
    if show_immediately {
        if let Err(failure) = present(parent, Some(&profile.id), Some(bounds)) {
            let _ = disconnect(parent, &profile.id);
            return Err(failure);
        }
    }
    let code = unsafe { rdp_host_connect(host) };
    if code < 0 {
        let _ = disconnect(parent, &profile.id);
        return Err(error("connect", code));
    }
    Ok(())
}

pub fn present(parent: isize, id: Option<&str>, bounds: Option<Bounds>) -> Result<(), String> {
    present_with_overlay(parent, id, bounds, None)
}

/// Bounds and overlay are physical pixels relative to the presentation parent's client area.
pub fn present_with_overlay(
    parent: isize,
    id: Option<&str>,
    bounds: Option<Bounds>,
    overlay: Option<Bounds>,
) -> Result<(), String> {
    if let Some(overlay) = overlay {
        dimensions(overlay)?;
    }
    let target = id
        .map(|id| {
            let (host, display_parent) = SESSIONS
                .with(|sessions| {
                    sessions
                        .borrow()
                        .get(&(parent, id.to_owned()))
                        .map(|session| (session.host, session.display_parent))
                })
                .ok_or("RDP session not found")?;
            if display_parent != parent {
                return Ok::<_, String>(None);
            }
            let bounds = bounds.ok_or("RDP view bounds are required")?;
            dimensions(bounds)?;
            Ok(Some((id.to_owned(), host, bounds)))
        })
        .transpose()?
        .flatten();

    let hidden_hosts = SESSIONS.with(|sessions| {
        let sessions = sessions.borrow();
        sessions
            .iter()
            .filter(|((window, session_id), session)| {
                *window == parent
                    && session.display_parent == parent
                    && session.bounds.is_some()
                    && target.as_ref().map(|(id, _, _)| id.as_str()) != Some(session_id.as_str())
            })
            .map(|(key, session)| (key.clone(), session.host))
            .collect::<Vec<_>>()
    });
    let hid_host = !hidden_hosts.is_empty();
    for (key, host) in hidden_hosts {
        let code = unsafe { rdp_host_present(host, 0, 0, 0, 0, 0) };
        if code < 0 {
            return Err(error("hide", code));
        }
        set_bounds(&key, None);
    }
    if hid_host {
        clip_webview(parent, std::ptr::null_mut(), None)?;
    }

    if let Some((id, host, bounds)) = target {
        show(&(parent, id), parent, host, bounds, overlay)?;
    } else {
        clip_webview(parent, std::ptr::null_mut(), None)?;
    }
    Ok(())
}

fn set_bounds(key: &(isize, String), bounds: Option<Bounds>) {
    SESSIONS.with(|sessions| {
        if let Some(session) = sessions.borrow_mut().get_mut(key) {
            session.bounds = bounds;
            if bounds.is_none() {
                session.overlay = None;
            }
        }
    });
}

fn show(
    key: &(isize, String),
    parent: isize,
    host: *mut c_void,
    bounds: Bounds,
    overlay: Option<Bounds>,
) -> Result<(), String> {
    let (width, height) = dimensions(bounds)?;
    let code = unsafe { rdp_host_present(host, 1, bounds.x, bounds.y, width, height) };
    if code < 0 {
        return Err(error("show", code));
    }
    let (enabled, x, y, overlay_width, overlay_height) = overlay_arguments(overlay)?;
    let code =
        unsafe { rdp_host_overlay(host, parent, enabled, x, y, overlay_width, overlay_height) };
    let result = if code < 0 {
        Err(error("compose RDP overlay", code))
    } else {
        clip_webview(parent, host, overlay)
    };
    if let Err(failure) = result {
        let _ = unsafe { rdp_host_present(host, 0, 0, 0, 0, 0) };
        let _ = clip_webview(parent, std::ptr::null_mut(), None);
        set_bounds(key, None);
        return Err(failure);
    }
    set_bounds(key, Some(bounds));
    SESSIONS.with(|sessions| {
        if let Some(session) = sessions.borrow_mut().get_mut(key) {
            session.overlay = overlay;
        }
    });
    Ok(())
}

pub fn presentation_parent(parent: isize, id: &str) -> Result<isize, String> {
    SESSIONS
        .with(|sessions| {
            sessions
                .borrow()
                .get(&(parent, id.to_owned()))
                .map(|session| session.display_parent)
        })
        .ok_or_else(|| "RDP session not found".into())
}

pub fn relocate(parent: isize, id: &str, destination: isize) -> Result<(), String> {
    let key = (parent, id.to_owned());
    let (host, old_parent, old_bounds, old_overlay, clear_old_clip) =
        SESSIONS.with(|sessions| {
            let sessions = sessions.borrow();
            let session = sessions.get(&key).ok_or("RDP session not found")?;
            if sessions.iter().any(|(other_key, other)| {
                *other_key != key
                    && other.display_parent == destination
                    && (destination != parent || other_key.0 != parent)
            }) {
                return Err("RDP destination already has a session");
            }
            let clear_old_clip = !sessions.iter().any(|(other_key, other)| {
                *other_key != key
                    && other.display_parent == session.display_parent
                    && other.bounds.is_some()
            });
            Ok((
                session.host,
                session.display_parent,
                session.bounds,
                session.overlay,
                clear_old_clip,
            ))
        })?;
    if destination == old_parent {
        let code = unsafe { rdp_host_reparent(host, old_parent, destination) };
        return if code < 0 {
            Err(error("validate parent", code))
        } else {
            Ok(())
        };
    }
    if old_bounds.is_some() {
        let code = unsafe { rdp_host_present(host, 0, 0, 0, 0, 0) };
        if code < 0 {
            return Err(error("hide", code));
        }
        set_bounds(&key, None);
    }
    if clear_old_clip {
        if let Err(failure) = clip_webview(old_parent, std::ptr::null_mut(), None) {
            if let Some(bounds) = old_bounds {
                let _ = show(&key, old_parent, host, bounds, old_overlay);
            }
            return Err(failure);
        }
    }
    let code = unsafe { rdp_host_reparent(host, old_parent, destination) };
    if code < 0 {
        if let Some(bounds) = old_bounds {
            let _ = show(&key, old_parent, host, bounds, old_overlay);
        }
        return Err(error("reparent", code));
    }
    SESSIONS.with(|sessions| {
        if let Some(session) = sessions.borrow_mut().get_mut(&key) {
            session.display_parent = destination;
        }
    });
    Ok(())
}

pub fn present_detached_with_overlay(
    parent: isize,
    id: &str,
    destination: isize,
    bounds: Option<Bounds>,
    overlay: Option<Bounds>,
) -> Result<(), String> {
    if let Some(overlay) = overlay {
        dimensions(overlay)?;
    }
    let key = (parent, id.to_owned());
    let (host, visible) = SESSIONS.with(|sessions| {
        let sessions = sessions.borrow();
        let session = sessions.get(&key).ok_or("RDP session not found")?;
        if destination == parent || session.display_parent != destination {
            return Err("RDP session is not in the requested detached window");
        }
        Ok((session.host, session.bounds.is_some()))
    })?;
    let code = unsafe { rdp_host_reparent(host, destination, destination) };
    if code < 0 {
        return Err(error("validate detached window", code));
    }
    if let Some(bounds) = bounds {
        show(&key, destination, host, bounds, overlay)
    } else if visible {
        let code = unsafe { rdp_host_present(host, 0, 0, 0, 0, 0) };
        if code < 0 {
            return Err(error("hide", code));
        }
        set_bounds(&key, None);
        clip_webview(destination, std::ptr::null_mut(), None)
    } else {
        clip_webview(destination, std::ptr::null_mut(), None)
    }
}

fn overlay_arguments(overlay: Option<Bounds>) -> Result<(i32, i32, i32, i32, i32), String> {
    match overlay {
        Some(bounds) => {
            let (width, height) = dimensions(bounds)?;
            Ok((1, bounds.x, bounds.y, width, height))
        }
        None => Ok((0, 0, 0, 0, 0)),
    }
}

fn clip_webview(parent: isize, host: *mut c_void, overlay: Option<Bounds>) -> Result<(), String> {
    let (enabled, x, y, width, height) = overlay_arguments(overlay)?;
    let code = unsafe { rdp_clip_webview(parent, host, enabled, x, y, width, height) };
    if code < 0 {
        return Err(error("compose desktop viewport", code));
    }
    Ok(())
}

pub fn disconnect(parent: isize, id: &str) -> Result<(), String> {
    let key = (parent, id.to_owned());
    let (display_parent, clear_clip) = SESSIONS
        .with(|sessions| {
            let sessions = sessions.borrow();
            sessions.get(&key).map(|session| {
                let clear_clip = !sessions.iter().any(|(other_key, other)| {
                    *other_key != key
                        && other.display_parent == session.display_parent
                        && other.bounds.is_some()
                });
                (session.display_parent, clear_clip)
            })
        })
        .ok_or("RDP session not found")?;
    if clear_clip {
        clip_webview(display_parent, std::ptr::null_mut(), None)?;
    }
    let session = SESSIONS
        .with(|sessions| sessions.borrow_mut().remove(&key))
        .ok_or("RDP session not found")?;
    unsafe { rdp_host_destroy(session.host) };
    Ok(())
}

pub fn connection_state(parent: isize, id: &str) -> Result<&'static str, String> {
    let host = SESSIONS
        .with(|sessions| {
            sessions
                .borrow()
                .get(&(parent, id.to_owned()))
                .map(|session| session.host)
        })
        .ok_or("RDP session not found")?;
    let mut state = 0;
    let code = unsafe { rdp_host_connection_state(host, &mut state) };
    if code < 0 {
        return Err(error("read connection status", code));
    }
    Ok(match state {
        1 => "connected",
        2 => "connecting",
        _ => "disconnected",
    })
}

/// Returns the control's desktop size properties, which may not yet reflect a
/// server-negotiated resolution while a connection or reconnect is in progress.
pub fn desktop_size(parent: isize, id: &str) -> Result<DesktopSize, String> {
    let host = SESSIONS
        .with(|sessions| {
            sessions
                .borrow()
                .get(&(parent, id.to_owned()))
                .map(|session| session.host)
        })
        .ok_or("RDP session not found")?;
    let (mut width, mut height) = (0, 0);
    let code = unsafe { rdp_host_desktop_size(host, &mut width, &mut height) };
    if code < 0 {
        return Err(error("read desktop size", code));
    }
    if width <= 0 || height <= 0 {
        return Err("RDP control returned an invalid desktop size".into());
    }
    Ok(DesktopSize {
        width: width as u32,
        height: height as u32,
    })
}

/// Starts a reconnect and returns the requested size, not a server-confirmed size.
pub fn reconnect(
    parent: isize,
    id: &str,
    display_parent: isize,
    bounds: Bounds,
    desktop_size: DesktopSize,
) -> Result<DesktopSize, String> {
    dimensions(bounds)?;
    let (host, overlay, reconnect_credential) = SESSIONS.with(|sessions| {
        let sessions = sessions.borrow();
        let session = sessions
            .get(&(parent, id.to_owned()))
            .ok_or("RDP session not found")?;
        if session.display_parent != display_parent {
            return Err("RDP session is not in the requested presentation window");
        }
        Ok((
            session.host,
            session.overlay,
            Rc::clone(&session.reconnect_credential),
        ))
    })?;
    let code = unsafe { rdp_host_reparent(host, display_parent, display_parent) };
    if code < 0 {
        return Err(error("validate presentation window", code));
    }
    let mut state = 0;
    let code = unsafe { rdp_host_connection_state(host, &mut state) };
    if code < 0 {
        return Err(error("read connection status", code));
    }
    if state != 0 && state != 1 {
        return Err("RDP session is connecting or transitioning; wait before reconnecting".into());
    }
    let saved_credential;
    let credential = match reconnect_credential.as_ref() {
        ReconnectCredential::Saved(profile) => {
            saved_credential =
                crate::credentials::read(profile)?.map(|secret| wide_credential(&secret));
            saved_credential.as_ref()
        }
        ReconnectCredential::OneTime(secret) => Some(secret),
    };
    if display_parent == parent {
        present_with_overlay(parent, Some(id), Some(bounds), overlay)?;
    } else {
        present_detached_with_overlay(parent, id, display_parent, Some(bounds), overlay)?;
    }
    let mut status = -1;
    let mut stage = std::ptr::null();
    let code = unsafe {
        rdp_host_reconnect(
            host,
            desktop_size.width,
            desktop_size.height,
            credential.map_or(std::ptr::null(), |secret| secret.as_ptr()),
            &mut status,
            &mut stage,
        )
    };
    if code < 0 {
        let label = if stage.is_null() {
            "reconnect"
        } else {
            unsafe {
                std::ffi::CStr::from_ptr(stage.cast())
                    .to_str()
                    .unwrap_or("reconnect")
            }
        };
        return Err(error(label, code));
    }
    match status {
        0 => Ok(desktop_size),
        -2 => Err("RDP session is connecting or transitioning; wait before reconnecting".into()),
        _ => Err(format!(
            "RDP control returned an unknown reconnect status ({status})"
        )),
    }
}

pub fn destroy(parent: isize) {
    let sessions = SESSIONS.with(|sessions| {
        let mut sessions = sessions.borrow_mut();
        let keys: Vec<_> = sessions
            .keys()
            .filter(|(window, _)| *window == parent)
            .cloned()
            .collect();
        keys.into_iter()
            .filter_map(|key| sessions.remove(&key))
            .collect::<Vec<_>>()
    });
    for session in sessions {
        let has_visible_session = SESSIONS.with(|sessions| {
            sessions.borrow().values().any(|other| {
                other.display_parent == session.display_parent && other.bounds.is_some()
            })
        });
        if !has_visible_session {
            let _ = clip_webview(session.display_parent, std::ptr::null_mut(), None);
        }
        unsafe { rdp_host_destroy(session.host) };
    }
}
