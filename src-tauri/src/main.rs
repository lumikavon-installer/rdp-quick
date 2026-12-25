#![cfg_attr(windows, windows_subsystem = "windows")]

use rdp_quick_core::{
    DEFAULT_DESKTOP_HEIGHT, DEFAULT_DESKTOP_WIDTH, Engine, Profile, valid_id, valid_text,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use zeroize::Zeroizing;

#[cfg(windows)]
mod activex;
mod control;
#[cfg(windows)]
mod credentials;
#[cfg(windows)]
mod display;
#[cfg(windows)]
mod mstsc;
#[cfg(windows)]
mod ssh;
mod sync;
mod workspace;
#[cfg(windows)]
use activex::Bounds;
#[cfg(not(windows))]
type Bounds = serde_json::Value;
use workspace::{Workspace, WorkspaceStore};

const DEFAULT_OPEN_SHORTCUT: &str = "Alt+Shift+R";
const MAX_CONFIG_BYTES: usize = 262144;
const CHINESE_NAME: &str = "RDP快速连接";
const ENGLISH_NAME: &str = "rdp-quick";

fn installed_app_name() -> &'static str {
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|directory| directory.join("install-language.txt"))
        })
        .and_then(|path| fs::read_to_string(path).ok())
        .filter(|language| language.trim().eq_ignore_ascii_case("en"))
        .map_or(CHINESE_NAME, |_| ENGLISH_NAME)
}

static NONCE: AtomicU64 = AtomicU64::new(0);
fn nonce() -> String {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{}-{ns}-{}",
        std::process::id(),
        NONCE.fetch_add(1, Ordering::Relaxed)
    )
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    id: String,
    name: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ViewMode {
    #[default]
    List,
    Grid,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SshSettings {
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) identity_file: String,
    pub(crate) certificate_file: String,
}

impl Default for SshSettings {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl SshSettings {
    const DEFAULT: Self = Self {
        port: 22,
        username: String::new(),
        identity_file: String::new(),
        certificate_file: String::new(),
    };

    fn validate(&mut self) -> Result<(), String> {
        if self.port == 0 {
            return Err("SSH 端口须为 1–65535。".into());
        }
        if !valid_text(&self.username, 128)
            || !valid_text(&self.identity_file, 1024)
            || !valid_text(&self.certificate_file, 1024)
        {
            return Err("SSH 用户名或文件路径无效或过长。".into());
        }
        self.username = self.username.trim().to_owned();
        for path in [&mut self.identity_file, &mut self.certificate_file] {
            if path.trim().is_empty() {
                path.clear();
            }
        }
        Ok(())
    }

    pub(crate) fn effective_username<'a>(&'a self, profile: &'a Profile) -> &'a str {
        if self.username.is_empty() {
            &profile.user
        } else {
            &self.username
        }
    }

    #[cfg(windows)]
    fn has_key_auth(&self) -> bool {
        !self.identity_file.is_empty() || !self.certificate_file.is_empty()
    }

    #[cfg(windows)]
    fn endpoint<'a>(&'a self, profile: &'a Profile) -> (&'a str, u16, &'a str) {
        (&profile.host, self.port, self.effective_username(profile))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    profiles: Vec<Profile>,
    ssh_profiles: BTreeMap<String, SshSettings>,
    groups: Vec<Group>,
    default_id: Option<String>,
    default_width: u16,
    default_height: u16,
    view_mode: ViewMode,
    sidebar_width: u16,
    #[serde(rename = "rdpc_path", skip_serializing)]
    _legacy_client_path: serde::de::IgnoredAny,
    close_to_tray: bool,
    minimize_to_tray: bool,
    silent_start: bool,
    open_shortcut: String,
    panel_shortcut_enabled: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            ssh_profiles: BTreeMap::new(),
            groups: Vec::new(),
            default_id: None,
            default_width: DEFAULT_DESKTOP_WIDTH,
            default_height: DEFAULT_DESKTOP_HEIGHT,
            view_mode: ViewMode::List,
            sidebar_width: 225,
            _legacy_client_path: serde::de::IgnoredAny,
            close_to_tray: true,
            minimize_to_tray: true,
            silent_start: true,
            open_shortcut: DEFAULT_OPEN_SHORTCUT.into(),
            panel_shortcut_enabled: true,
        }
    }
}
impl Config {
    fn ssh_settings(&self, id: &str) -> &SshSettings {
        static DEFAULTS: SshSettings = SshSettings::DEFAULT;
        self.ssh_profiles.get(id).unwrap_or(&DEFAULTS)
    }

    #[cfg(any(windows, test))]
    fn apply_desktop_defaults(&self, profile: &mut Profile) {
        profile.width.get_or_insert(self.default_width);
        profile.height.get_or_insert(self.default_height);
    }

    fn registered_panel_shortcut(&self) -> Result<Option<Shortcut>, String> {
        self.panel_shortcut_enabled
            .then(|| panel_shortcut(&self.open_shortcut))
            .transpose()
    }

    fn checked(mut self) -> Result<Self, String> {
        if self.profiles.len() > 100
            || self.groups.len() > 100
            || !(130..=620).contains(&self.sidebar_width)
        {
            return Err("配置超出允许范围。".into());
        }
        if !(200..=8192).contains(&self.default_width)
            || !(200..=8192).contains(&self.default_height)
        {
            return Err("默认分辨率的宽和高须为 200–8192。".into());
        }
        self.open_shortcut = self.open_shortcut.trim().to_owned();
        panel_shortcut(&self.open_shortcut)?;
        let mut group_ids = std::collections::HashSet::new();
        let mut group_names = std::collections::HashSet::new();
        for group in &mut self.groups {
            group.name = group.name.trim().to_owned();
            if !valid_id(&group.id)
                || matches!(group.id.as_str(), "all" | "ungrouped")
                || group.name.is_empty()
                || !valid_text(&group.name, 80)
            {
                return Err("分组名称或 ID 无效。".into());
            }
            if !group_ids.insert(group.id.as_str())
                || !group_names.insert(group.name.to_lowercase())
            {
                return Err("分组名称或 ID 重复。".into());
            }
        }
        let mut ids = std::collections::HashSet::new();
        self.profiles = self
            .profiles
            .into_iter()
            .map(|mut profile| {
                profile.engine = Engine::Activex;
                profile.checked()
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !self.profiles.iter().all(|p| ids.insert(p.id.as_str())) {
            return Err("连接 ID 重复。".into());
        }
        self.ssh_profiles.retain(|id, _| ids.contains(id.as_str()));
        for settings in self.ssh_profiles.values_mut() {
            settings.validate()?;
        }
        if self.profiles.iter().any(|p| {
            p.group_id
                .as_deref()
                .is_some_and(|id| !group_ids.contains(id))
        }) {
            return Err("连接所属分组不存在。".into());
        }
        if self
            .default_id
            .as_ref()
            .is_some_and(|id| !ids.contains(id.as_str()))
        {
            return Err("默认连接不存在。".into());
        }
        Ok(self)
    }
}

fn panel_shortcut(accelerator: &str) -> Result<Shortcut, String> {
    if !valid_text(accelerator, 64) {
        return Err("快捷键格式无效。".into());
    }
    let shortcut: Shortcut = accelerator.parse().map_err(|_| "快捷键格式无效。")?;
    if shortcut.mods.is_empty() {
        return Err("快捷键至少需要一个修饰键。".into());
    }
    if shortcut.id() == quick_connect_shortcut().id() {
        return Err("Ctrl + Alt + F10 已用于连接默认桌面。".into());
    }
    if shortcut.mods == Modifiers::ALT && matches!(shortcut.key, Code::ArrowLeft | Code::ArrowRight)
    {
        return Err("Alt + 左右键已用于切换活动连接。".into());
    }
    Ok(shortcut)
}

fn quick_connect_shortcut() -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::F10)
}

struct AppState {
    app_name: &'static str,
    path: PathBuf,
    config: Mutex<Config>,
    config_revision: AtomicU64,
    config_error: Option<String>,
    tray_ready: bool,
    workspace: WorkspaceStore,
    window_restored: AtomicBool,
}

#[derive(Serialize)]
struct Status {
    app_name: &'static str,
    config: Config,
    config_revision: u64,
    load_error: Option<String>,
    autostart: Option<bool>,
    shortcuts: Vec<String>,
    platform_supported: bool,
    tray_ready: bool,
    dev_mode: bool,
    saved_password_ids: Vec<String>,
    saved_ssh_password_ids: Vec<String>,
    workspace: Workspace,
    window_visible: bool,
}

fn same_target(left: &Profile, right: &Profile) -> bool {
    left.host == right.host
        && left.port == right.port
        && left.user == right.user
        && left.domain == right.domain
}

fn checked_workspace(mut workspace: Workspace, config: &Config) -> Workspace {
    if !matches!(workspace.selected_group.as_str(), "all" | "ungrouped")
        && !config
            .groups
            .iter()
            .any(|group| group.id == workspace.selected_group)
    {
        workspace.selected_group = "all".into();
    }
    let mut seen = std::collections::HashSet::new();
    workspace.session_ids.retain(|id| {
        config.profiles.iter().any(|profile| profile.id == *id) && seen.insert(id.clone())
    });
    if !workspace
        .active_session
        .as_ref()
        .is_some_and(|id| workspace.session_ids.contains(id))
    {
        workspace.active_session = workspace.session_ids.first().cloned();
    }
    workspace.show_sessions &= workspace.active_session.is_some();
    workspace
}

fn window_visible(window: &WebviewWindow) -> bool {
    if window.is_visible().ok() != Some(true) || window.is_minimized().ok() != Some(false) {
        return false;
    }
    #[cfg(windows)]
    return window_on_monitor(window);
    #[cfg(not(windows))]
    true
}

#[cfg(windows)]
fn window_on_monitor(window: &WebviewWindow) -> bool {
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
        UI::WindowsAndMessaging::GetWindowRect,
    };

    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    let mut bounds = RECT::default();
    // A window can retain the minimized position (-32000, -32000) without being iconic.
    unsafe {
        GetWindowRect(hwnd.0, &mut bounds) != 0
            && !MonitorFromRect(&bounds, MONITOR_DEFAULTTONULL).is_null()
    }
}

fn load(path: &Path) -> Result<Config, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut data = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, MAX_CONFIG_BYTES as u64 + 1),
        &mut data,
    )
    .map_err(|e| e.to_string())?;
    if data.len() > MAX_CONFIG_BYTES {
        return Err("现有配置超出大小限制。".into());
    }
    serde_json::from_slice::<Config>(&data)
        .map_err(|_| "现有配置格式不正确，原文件已保留。".to_string())?
        .checked()
}

fn store(path: &Path, config: &Config) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    if data.len() > MAX_CONFIG_BYTES {
        return Err("配置超出大小限制。".into());
    }
    let parent = path.parent().ok_or("无法定位本地配置目录。")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = parent.join(format!("settings-{}.tmp", nonce()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| -> std::io::Result<()> {
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e| e.to_string())
}

#[tauri::command]
fn status(app: AppHandle, s: State<AppState>) -> Result<Status, String> {
    let (config, config_revision, saved_password_ids, saved_ssh_password_ids) = {
        let config = s.config.lock().map_err(|_| "配置暂不可用。")?;
        #[cfg(windows)]
        let (saved_password_ids, saved_ssh_password_ids) = {
            let mut saved_password_ids = Vec::new();
            let mut saved_ssh_password_ids = Vec::new();
            for profile in &config.profiles {
                if credentials::read(profile).is_ok_and(|secret| secret.is_some()) {
                    saved_password_ids.push(profile.id.clone());
                }
                if credentials::read_ssh(profile, config.ssh_settings(&profile.id))
                    .is_ok_and(|secret| secret.is_some())
                {
                    saved_ssh_password_ids.push(profile.id.clone());
                }
            }
            (saved_password_ids, saved_ssh_password_ids)
        };
        #[cfg(not(windows))]
        let (saved_password_ids, saved_ssh_password_ids) = (Vec::new(), Vec::new());
        (
            config.clone(),
            s.config_revision.load(Ordering::Relaxed),
            saved_password_ids,
            saved_ssh_password_ids,
        )
    };
    let global_shortcuts = app.global_shortcut();
    let mut shortcuts = Vec::new();
    if config
        .registered_panel_shortcut()?
        .is_some_and(|shortcut| global_shortcuts.is_registered(shortcut))
    {
        shortcuts.push(
            config
                .open_shortcut
                .split('+')
                .collect::<Vec<_>>()
                .join(" + "),
        );
    }
    if global_shortcuts.is_registered(quick_connect_shortcut()) {
        shortcuts.push("Ctrl + Alt + F10".into());
    }
    let workspace = checked_workspace(s.workspace.current(), &config);
    Ok(Status {
        app_name: s.app_name,
        config,
        config_revision,
        load_error: s.config_error.clone(),
        autostart: app.autolaunch().is_enabled().ok(),
        shortcuts,
        platform_supported: cfg!(windows),
        tray_ready: s.tray_ready,
        dev_mode: cfg!(debug_assertions),
        saved_password_ids,
        saved_ssh_password_ids,
        workspace,
        window_visible: app
            .get_webview_window("main")
            .as_ref()
            .is_some_and(window_visible),
    })
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum CredentialKind {
    #[default]
    Rdp,
    Ssh,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum CredentialChange {
    Set {
        id: String,
        #[serde(default)]
        kind: CredentialKind,
        #[serde(deserialize_with = "deserialize_secret")]
        password: Zeroizing<String>,
    },
    Remove {
        id: String,
        #[serde(default)]
        kind: CredentialKind,
    },
}

impl CredentialChange {
    fn edit(&self) -> (CredentialKind, &str, Option<&str>) {
        match self {
            Self::Set { id, kind, password } => (*kind, id, Some(password.as_str())),
            Self::Remove { id, kind } => (*kind, id, None),
        }
    }
}

fn deserialize_secret<'de, D: serde::Deserializer<'de>>(
    source: D,
) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(source).map(Zeroizing::new)
}

fn check_credential_changes(changes: &[CredentialChange], config: &Config) -> Result<(), String> {
    if changes.len() > 200 {
        return Err("凭据数量超出允许范围。".into());
    }
    let mut ids = std::collections::HashSet::new();
    for change in changes {
        let (kind, id, secret) = change.edit();
        if !ids.insert((kind, id)) {
            return Err("凭据连接 ID 重复。".into());
        }
        let profile = config
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .ok_or("找不到要保存凭据的连接。")?;
        if let Some(secret) = secret {
            #[cfg(windows)]
            if !credentials::valid_secret(kind, secret) {
                return Err("密码无效或过长。".into());
            }
            #[cfg(not(windows))]
            let _ = secret;
            if kind == CredentialKind::Ssh
                && config
                    .ssh_settings(id)
                    .effective_username(profile)
                    .is_empty()
            {
                return Err("保存 SSH 密码需要用户名。".into());
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn store_config_with_credentials(
    path: &Path,
    config: &Config,
    previous: &Config,
    invalidated_rdp: &[&Profile],
    changes: Vec<CredentialChange>,
) -> Result<(), String> {
    let mut edits = Vec::with_capacity(changes.len());
    for change in &changes {
        let (kind, id, secret) = change.edit();
        let profile = config
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .ok_or("找不到要保存凭据的连接。")?;
        edits.push((kind, profile, secret));
    }

    let invalidated_ssh = previous.profiles.iter().filter(|old| {
        let old_endpoint = previous.ssh_settings(&old.id).endpoint(old);
        !config.profiles.iter().any(|new| {
            new.id == old.id && config.ssh_settings(&new.id).endpoint(new) == old_endpoint
        })
    });
    let operations = invalidated_rdp
        .iter()
        .map(|profile| (CredentialKind::Rdp, *profile))
        .chain(invalidated_ssh.map(|profile| (CredentialKind::Ssh, profile)))
        .filter(|(kind, profile)| {
            !edits
                .iter()
                .any(|(edited_kind, edited, _)| edited_kind == kind && edited.id == profile.id)
        })
        .map(|(kind, profile)| (kind, profile, None))
        .chain(edits.iter().copied());
    let snapshots = operations
        .map(|(kind, profile, secret)| {
            Ok((
                kind,
                profile,
                secret,
                credentials::Credential::snapshot(kind, &profile.id)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut applied = 0;
    let result = (|| {
        for (kind, profile, secret, snapshot) in &snapshots {
            if let Some(secret) = secret {
                credentials::write(*kind, profile, config.ssh_settings(&profile.id), secret)?;
            } else if snapshot.is_some() {
                credentials::remove(*kind, &profile.id)?;
            }
            applied += 1;
        }
        store(path, config)
    })();
    if result.is_err() {
        let mut rollback_failed = false;
        for (kind, profile, secret, snapshot) in snapshots.iter().take(applied).rev() {
            let restored = match snapshot {
                Some(snapshot) => snapshot.restore(),
                None if secret.is_some() => credentials::remove(*kind, &profile.id),
                None => Ok(()),
            };
            rollback_failed |= restored.is_err();
        }
        if rollback_failed {
            return Err("保存失败，无法完全恢复 Windows 凭据。".into());
        }
    }
    result
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    config: Config,
    credential: Option<CredentialChange>,
    credentials: Option<Vec<CredentialChange>>,
    expected_revision: Option<u64>,
    s: State<AppState>,
) -> Result<Config, String> {
    let saved = {
        let mut current = s.config.lock().map_err(|_| "配置暂不可用。")?;
        if expected_revision
            .is_some_and(|revision| revision != s.config_revision.load(Ordering::Relaxed))
        {
            return Err("CONFIG_CHANGED".into());
        }
        let mut changes = credentials.unwrap_or_default();
        changes.extend(credential);
        commit_config(&app, &s, &mut current, config, changes)?
    };
    sync::local_changed(&app);
    Ok(saved)
}

fn commit_config(
    app: &AppHandle,
    s: &AppState,
    current: &mut Config,
    config: Config,
    credentials: Vec<CredentialChange>,
) -> Result<Config, String> {
    if s.config_error.is_some() {
        return Err("配置未加载，未覆盖原文件。".into());
    }
    let config = config.checked()?;
    check_credential_changes(&credentials, &config)?;
    let old_shortcut = current.registered_panel_shortcut()?;
    let new_shortcut = config.registered_panel_shortcut()?;
    let shortcut_changed =
        old_shortcut.map(|shortcut| shortcut.id()) != new_shortcut.map(|shortcut| shortcut.id());
    let register = new_shortcut.filter(|_| shortcut_changed);
    let shortcuts = app.global_shortcut();
    #[cfg(not(windows))]
    if !credentials.is_empty() {
        return Err("保存连接凭据仅支持 Windows。".into());
    }
    if let Some(new_shortcut) = register {
        shortcuts
            .register(new_shortcut)
            .map_err(|_| format!("无法注册 {}。请检查是否已被占用。", config.open_shortcut))?;
    }
    let invalidated = current
        .profiles
        .iter()
        .filter(|old| {
            !config
                .profiles
                .iter()
                .any(|new| new.id == old.id && same_target(old, new))
        })
        .collect::<Vec<_>>();
    let previous_workspace = s.workspace.current();
    let mut workspace = previous_workspace.clone();
    workspace
        .session_ids
        .retain(|id| !invalidated.iter().any(|old| old.id == *id));
    let workspace = checked_workspace(workspace, &config);
    let workspace_changed = workspace != previous_workspace;
    let mut workspace_written = false;
    let result = (|| {
        if workspace_changed {
            s.workspace.update(workspace)?;
            workspace_written = true;
        }
        #[cfg(windows)]
        return store_config_with_credentials(&s.path, &config, current, &invalidated, credentials);
        #[cfg(not(windows))]
        store(&s.path, &config)
    })();
    if let Err(error) = result {
        if workspace_written {
            let _ = s.workspace.update(previous_workspace);
        }
        if let Some(new_shortcut) = register {
            let _ = shortcuts.unregister(new_shortcut);
        }
        return Err(error);
    }
    *current = config.clone();
    s.config_revision.fetch_add(1, Ordering::Relaxed);
    if let Some(old_shortcut) =
        old_shortcut.filter(|shortcut| shortcut_changed && shortcuts.is_registered(*shortcut))
    {
        let _ = shortcuts.unregister(old_shortcut);
    }
    Ok(config)
}

#[tauri::command]
fn save_workspace(workspace: Workspace, s: State<AppState>) -> Result<Workspace, String> {
    if s.config_error.is_some() {
        return Err("连接配置尚未加载。".into());
    }
    let config = s.config.lock().map_err(|_| "配置暂不可用。")?;
    let workspace = checked_workspace(workspace, &config);
    if workspace == s.workspace.current() {
        return Ok(workspace);
    }
    s.workspace.update(workspace)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let manager = app.autolaunch();
    if enabled {
        manager.enable()
    } else {
        manager.disable()
    }
    .map_err(|e| e.to_string())?;
    manager.is_enabled().map_err(|e| e.to_string())
}

fn show(app: &AppHandle) -> Result<(), String> {
    let window = app.get_webview_window("main").ok_or("窗口不存在。")?;
    let state = app.try_state::<AppState>();
    if window.is_minimized().map_err(|error| error.to_string())? {
        window.unminimize().map_err(|error| error.to_string())?;
    }
    if let Some(state) = &state {
        if !state.window_restored.swap(true, Ordering::AcqRel) {
            state.workspace.restore_window(&window, false);
        }
    }
    window.show().map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SW_SHOW, ShowWindow};

        let minimized = window.is_minimized().map_err(|error| error.to_string())?;
        if minimized || !window.is_visible().map_err(|error| error.to_string())? {
            // Tao may already consider the window shown while its HWND is hidden or iconic.
            let hwnd = window.hwnd().map_err(|error| error.to_string())?;
            unsafe { ShowWindow(hwnd.0, if minimized { SW_RESTORE } else { SW_SHOW }) };
        }
        if !window_on_monitor(&window) {
            if let Some(state) = &state {
                state.workspace.restore_window(&window, true);
            }
        }
        if !window_visible(&window) {
            return Err("无法显示主窗口。".into());
        }
    }
    let _ = window.set_focus();
    let _ = window.emit("rdp-window-shown", ());
    Ok(())
}
#[tauri::command]
fn hide(app: AppHandle) -> Result<(), String> {
    hide_main(&app)
}

fn hide_main(app: &AppHandle) -> Result<(), String> {
    let state = app.try_state::<AppState>().ok_or("主窗口尚未初始化。")?;
    if !state.tray_ready {
        return Err("托盘尚不可用，窗口未隐藏。".into());
    }
    let window = app.get_webview_window("main").ok_or("窗口不存在。")?;
    state.workspace.flush();
    window.hide().map_err(|error| error.to_string())?;
    let _ = window.emit("rdp-window-hidden", ());
    Ok(())
}

fn toggle_main(app: &AppHandle) -> Result<bool, String> {
    let window = app.get_webview_window("main").ok_or("窗口不存在。")?;
    let state = app.try_state::<AppState>().ok_or("主窗口尚未初始化。")?;
    if state.tray_ready && window_visible(&window) {
        hide_main(app)?;
        return Ok(false);
    }
    show(app)?;
    Ok(true)
}

#[cfg(windows)]
fn remove_context_menu(window: &WebviewWindow) {
    let _ = window.with_webview(|platform| unsafe {
        if let Ok(webview) = platform.controller().CoreWebView2() {
            if let Ok(settings) = webview.Settings() {
                let _ = settings.SetAreDefaultContextMenusEnabled(false);
            }
        }
    });
}

#[cfg(windows)]
static CYCLE_APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

#[cfg(windows)]
extern "C" fn native_cycle(direction: i32) {
    if let Some(app) = CYCLE_APP.get() {
        if direction == 0 {
            let _ = open_search(app);
        } else {
            let _ = app.emit_to("main", "rdp-cycle-session", direction);
        }
    }
}

fn open_search(app: &AppHandle) -> Result<(), String> {
    let target = app.clone();
    app.run_on_main_thread(move || match show(&target) {
        Ok(()) => {
            let _ = target.emit_to("main", "rdp-quick-search", ());
        }
        Err(error) => report(&target, error),
    })
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn rdp_open_search(app: AppHandle) -> Result<(), String> {
    open_search(&app)
}

#[tauri::command]
fn rdp_cycle(window: WebviewWindow, direction: i32) -> Result<(), String> {
    if !matches!(direction, -1 | 1) {
        return Err("切换连接的方向无效。".into());
    }
    window
        .app_handle()
        .emit_to("main", "rdp-cycle-session", direction)
        .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
    ToggleDevtools,
}

#[tauri::command]
fn window_action(
    window: WebviewWindow,
    s: State<AppState>,
    action: WindowAction,
) -> Result<(), String> {
    let result = match action {
        WindowAction::Minimize => {
            let minimize_to_tray = s
                .config
                .lock()
                .map_err(|_| "配置暂不可用。")?
                .minimize_to_tray;
            if s.tray_ready && minimize_to_tray {
                return hide_main(window.app_handle());
            } else {
                window.minimize()
            }
        }
        WindowAction::ToggleMaximize => {
            if window.is_maximized().map_err(|error| error.to_string())? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        WindowAction::Close => window.close(),
        WindowAction::ToggleDevtools => {
            #[cfg(all(debug_assertions, windows))]
            return toggle_webview2_devtools(&window);
            #[cfg(all(debug_assertions, not(windows)))]
            {
                if window.is_devtools_open() {
                    window.close_devtools();
                } else {
                    window.open_devtools();
                }
                return Ok(());
            }
            #[cfg(not(debug_assertions))]
            return Err("开发者工具仅在开发版中可用。".into());
        }
    };
    result.map_err(|error| error.to_string())
}

#[cfg(all(debug_assertions, windows))]
fn toggle_webview2_devtools(window: &WebviewWindow) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
        },
    };

    struct DevtoolsWindow {
        browser_pid: u32,
        hwnd: HWND,
    }

    unsafe extern "system" fn locate(hwnd: HWND, context: LPARAM) -> windows_sys::core::BOOL {
        let selection = unsafe { &mut *(context as *mut DevtoolsWindow) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == selection.browser_pid {
            let mut title = [0; 16];
            let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
            if length > 0
                && String::from_utf16_lossy(&title[..length as usize]).starts_with("DevTools")
            {
                selection.hwnd = hwnd;
                return 0;
            }
        }
        1
    }

    window
        .with_webview(|platform| unsafe {
            let Ok(webview) = platform.controller().CoreWebView2() else {
                return;
            };
            let mut browser_pid = 0;
            if webview.BrowserProcessId(&mut browser_pid).is_err() || browser_pid == 0 {
                return;
            }
            let mut selection = DevtoolsWindow {
                browser_pid,
                hwnd: std::ptr::null_mut(),
            };
            EnumWindows(Some(locate), &mut selection as *mut _ as LPARAM);
            if selection.hwnd.is_null() {
                let _ = webview.OpenDevToolsWindow();
            } else {
                PostMessageW(selection.hwnd, WM_CLOSE, 0, 0);
            }
        })
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn embedded_parent(window: &WebviewWindow) -> Result<isize, String> {
    window
        .hwnd()
        .map(|hwnd| hwnd.0 as isize)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn open_mstsc(app: AppHandle, profile: Profile, state: State<AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut profile = Profile {
            engine: Engine::Windows,
            ..profile
        }
        .checked()?;
        state
            .config
            .lock()
            .map_err(|_| "配置暂不可用。")?
            .apply_desktop_defaults(&mut profile);
        let endpoint = profile.endpoint();
        mstsc::open(&profile.mstsc_file()?, move || {
            let message = format!(
                "MSTSC 与 {endpoint} 的 TLS 握手失败。请检查 RDP 服务器证书是否受 Windows 信任，以及连接地址是否与证书名称匹配。"
            );
            let _ = app.emit_to("main", "rdp-mstsc-error", message);
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (app, profile, state);
        Err("使用 mstsc 打开仅支持 Windows。".into())
    }
}

#[tauri::command]
async fn open_ssh(id: String, state: State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        if !valid_id(&id) {
            return Err("SSH 连接 ID 无效。".into());
        }
        let (profile, settings, secret) = {
            let config = state.config.lock().map_err(|_| "配置暂不可用。")?;
            let profile = config
                .profiles
                .iter()
                .find(|profile| profile.id == id)
                .ok_or("找不到已保存的 SSH 连接。")?;
            let settings = config.ssh_settings(&id);
            let secret = if settings.has_key_auth() {
                None
            } else {
                credentials::read_ssh(profile, settings)?
            };
            (profile.clone(), settings.clone(), secret)
        };
        tauri::async_runtime::spawn_blocking(move || ssh::open(&profile, &settings, secret))
            .await
            .map_err(|error| error.to_string())?
    }
    #[cfg(not(windows))]
    {
        let _ = (id, state);
        Err("使用 SSH 打开仅支持 Windows。".into())
    }
}

// These synchronous commands run on the window thread that owns the ActiveX control.
#[tauri::command]
fn connect_embedded(
    window: WebviewWindow,
    profile: Profile,
    bounds: Bounds,
    password: Option<String>,
    saved_only: Option<bool>,
    state: State<AppState>,
) -> Result<String, String> {
    let password = password.map(Zeroizing::new);
    if window.label() != "main" {
        return Err("请从主窗口发起 RDP 连接。".into());
    }
    let profile = profile.checked()?;
    if profile.engine != Engine::Activex {
        return Err("请选择嵌入式 RDP 客户端。".into());
    }
    #[cfg(windows)]
    {
        let automatic = saved_only.unwrap_or(false);
        if automatic && (password.is_some() || !window_visible(&window)) {
            return Err("请打开面板后恢复已保存的连接。".into());
        }
        let mut profile = profile;
        {
            let config = state.config.lock().map_err(|_| "配置暂不可用。")?;
            if automatic
                && !config
                    .profiles
                    .iter()
                    .any(|saved| saved.id == profile.id && same_target(saved, &profile))
            {
                return Err("连接设置已变更，请手动重新连接。".into());
            }
            config.apply_desktop_defaults(&mut profile);
        }
        let use_saved_credentials_on_reconnect = password.is_none();
        let secret = match password {
            Some(secret) if credentials::valid_password(&secret) => Some(secret),
            Some(_) => return Err("密码无效或过长。".into()),
            None => credentials::read(&profile)?,
        };
        if automatic && secret.is_none() {
            return Err("此连接需要重新输入凭据。".into());
        }
        let bounds =
            display::clip_to_client(&window, Some(bounds))?.ok_or("远程桌面区域不可用。")?;
        activex::connect(
            embedded_parent(&window)?,
            &profile,
            bounds,
            secret.as_ref().map(|secret| secret.as_str()),
            use_saved_credentials_on_reconnect,
            !automatic,
        )?;
        Ok(profile.id)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, bounds, password, saved_only, state);
        Err("嵌入式 RDP 仅支持 Windows。".into())
    }
}

#[tauri::command]
fn present_embedded(
    window: WebviewWindow,
    id: Option<String>,
    bounds: Option<Bounds>,
    overlay: Option<Bounds>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("此窗口没有主会话视图。".into());
    }
    #[cfg(windows)]
    {
        let bounds = display::clip_to_client(&window, bounds)?;
        let overlay = display::clip_to_client(&window, overlay)?;
        activex::present_with_overlay(
            embedded_parent(&window)?,
            id.as_deref().filter(|_| bounds.is_some()),
            bounds,
            overlay,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (window, id, bounds, overlay);
        Err("嵌入式 RDP 仅支持 Windows。".into())
    }
}

#[tauri::command]
fn disconnect_embedded(window: WebviewWindow, id: String) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请从主窗口断开 RDP 连接。".into());
    }
    #[cfg(windows)]
    {
        activex::disconnect(embedded_parent(&window)?, &id)?;
        display::close_detached(window.app_handle(), &id);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (window, id);
        Err("嵌入式 RDP 仅支持 Windows。".into())
    }
}

#[tauri::command]
fn embedded_status(window: WebviewWindow, id: String) -> Result<&'static str, String> {
    if window.label() != "main" {
        return Err("此窗口没有主会话视图。".into());
    }
    #[cfg(windows)]
    {
        activex::connection_state(embedded_parent(&window)?, &id)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, id);
        Err("嵌入式 RDP 仅支持 Windows。".into())
    }
}

fn destroy_embedded(app: &AppHandle) {
    #[cfg(windows)]
    {
        if let Some(window) = app.get_webview_window("main") {
            if let Ok(parent) = embedded_parent(&window) {
                activex::destroy(parent);
            }
        }
        display::close_all_detached(app);
    }
    #[cfg(not(windows))]
    let _ = app;
}

fn report(app: &AppHandle, msg: String) {
    let _ = app.emit("rdp-status", msg);
}
fn connect_default(app: &AppHandle) {
    let Some(s) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(config) = s.config.lock() else {
        return;
    };
    let default_id = config.default_id.clone();
    drop(config);
    if let Err(error) = show(app) {
        report(app, error);
        return;
    }
    if let Some(id) = default_id {
        let _ = app.emit("rdp-request-embedded", id);
    } else {
        report(app, "先保存一条连接并设为默认。".into());
    }
}

fn requested_silence(args: impl IntoIterator<Item = String>, silent_autostart: bool) -> bool {
    args.into_iter()
        .skip(1)
        .any(|arg| arg == "--silent" || (silent_autostart && arg == "--autostart"))
}

fn main() {
    #[cfg(windows)]
    if ssh::run_askpass() {
        return;
    }
    let quick = quick_connect_shortcut();
    let quick_id = quick.id();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let silent_autostart = app
                .try_state::<AppState>()
                .and_then(|state| state.config.lock().ok().map(|config| config.silent_start))
                .unwrap_or(true);
            if !requested_silence(args, silent_autostart) {
                if let Err(error) = show(app) {
                    report(app, error);
                }
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() != ShortcutState::Released {
                        return;
                    }
                    let shortcut_id = shortcut.id();
                    let app_handle = app.clone();
                    if let Err(error) = app.run_on_main_thread(move || {
                        let app = &app_handle;
                        if shortcut_id == quick_id {
                            connect_default(app);
                        } else if app.try_state::<AppState>().is_some_and(|state| {
                            state.config.lock().ok().is_some_and(|config| {
                                config
                                    .registered_panel_shortcut()
                                    .ok()
                                    .flatten()
                                    .is_some_and(|panel| panel.id() == shortcut_id)
                            })
                        }) {
                            if let Err(error) = toggle_main(app) {
                                report(app, error);
                            }
                        }
                    }) {
                        report(app, error.to_string());
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            status,
            save_config,
            save_workspace,
            set_autostart,
            hide,
            rdp_cycle,
            rdp_open_search,
            sync::rdp_sync_status,
            sync::rdp_sync_now,
            window_action,
            open_mstsc,
            open_ssh,
            connect_embedded,
            present_embedded,
            disconnect_embedded,
            embedded_status,
            #[cfg(windows)]
            display::detach_embedded,
            #[cfg(windows)]
            display::reattach_embedded,
            #[cfg(windows)]
            display::detached_status,
            #[cfg(windows)]
            display::present_detached,
            #[cfg(windows)]
            display::rdp_reconnect,
            #[cfg(windows)]
            display::rdp_save_resolution,
            #[cfg(windows)]
            display::rdp_desktop_size,
            #[cfg(windows)]
            display::rdp_fullscreen
        ])
        .setup(move |app| {
            let directory = app.path().app_local_data_dir()?;
            let path = directory.join("settings.json");
            let (config, config_error) = match load(&path) {
                Ok(t) => (t, None),
                Err(e) => (Config::default(), Some(e)),
            };
            let app_name = installed_app_name();
            let (toggle_label, connect_label, quit_label) = if app_name == ENGLISH_NAME {
                ("Show or hide", "Connect to default desktop", "Quit")
            } else {
                ("显示或隐藏主窗口", "连接默认桌面", "退出")
            };
            let toggle = MenuItem::with_id(app, "toggle", toggle_label, true, None::<&str>)?;
            let connect = MenuItem::with_id(app, "connect", connect_label, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&toggle, &connect, &quit])?;
            let mut tray = TrayIconBuilder::with_id("rdpquick")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip(app_name)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "toggle" => {
                        if let Err(error) = toggle_main(app) {
                            report(app, error);
                        }
                    }
                    "connect" => connect_default(app),
                    "quit" => {
                        if let Some(state) = app.try_state::<AppState>() {
                            state.workspace.flush();
                        }
                        destroy_embedded(app);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        let app = tray.app_handle();
                        if let Err(error) = toggle_main(app) {
                            report(app, error);
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let tray_ready = tray.build(app).is_ok();
            if let Ok(Some(panel)) = config.registered_panel_shortcut() {
                let _ = app.global_shortcut().register(panel);
            }
            let _ = app.global_shortcut().register(quick);
            let silent = requested_silence(std::env::args(), config.silent_start);
            app.manage(AppState {
                app_name,
                path,
                config: Mutex::new(config),
                config_revision: AtomicU64::new(0),
                config_error,
                tray_ready,
                workspace: WorkspaceStore::load(directory.join("workspace.json")),
                window_restored: AtomicBool::new(false),
            });
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title(app_name);
                #[cfg(windows)]
                remove_context_menu(&window);
            }
            #[cfg(windows)]
            {
                let _ = CYCLE_APP.set(app.handle().clone());
                if let Err(error) = activex::install_cycle_handler(native_cycle) {
                    report(app.handle(), error);
                }
            }
            sync::start(app.handle(), directory.clone());
            control::start(app.handle(), &directory);
            if !silent || !tray_ready {
                if let Err(error) = show(app.handle()) {
                    report(app.handle(), error);
                }
            }
            Ok(())
        })
        .on_window_event(|w, event| {
            if w.label() != "main" {
                #[cfg(windows)]
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if let Some(id) = display::detached_id(w.label()) {
                        if let Err(error) = display::return_session(w.app_handle(), w.label(), id) {
                            api.prevent_close();
                            report(w.app_handle(), error);
                        }
                    }
                }
                return;
            }
            let Some(state) = w.app_handle().try_state::<AppState>() else {
                return;
            };
            let Ok((close_to_tray, minimize_to_tray)) = state.config.lock().map(|config| {
                (
                    state.tray_ready && config.close_to_tray,
                    state.tray_ready && config.minimize_to_tray,
                )
            }) else {
                return;
            };
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    state.workspace.flush();
                    if close_to_tray {
                        api.prevent_close();
                        let _ = hide_main(w.app_handle());
                    } else {
                        destroy_embedded(w.app_handle());
                    }
                }
                WindowEvent::Resized(_)
                    if minimize_to_tray && w.is_minimized().unwrap_or(false) =>
                {
                    // A restore can generate resize events before it finishes changing the HWND.
                    let window = w.clone();
                    tauri::async_runtime::spawn(async move {
                        let app = window.app_handle().clone();
                        let _ = app.run_on_main_thread(move || {
                            if window.is_minimized().ok() == Some(true)
                                && window.is_visible().ok() == Some(true)
                            {
                                let _ = hide_main(window.app_handle());
                            }
                        });
                    });
                }
                WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                    if state.window_restored.load(Ordering::Acquire) =>
                {
                    if let Some(window) = w.app_handle().get_webview_window("main") {
                        state.workspace.remember_window(&window);
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("快连工具无法启动");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_saved_profiles_and_checks_group_references() {
        let mut config: Config = serde_json::from_value(serde_json::json!({
            "profiles": [{
                "id": "office", "name": "办公室", "host": "office.example", "port": 3389,
                "user": "", "domain": "", "width": null, "height": null,
                "fullscreen": false, "multimon": false, "engine": "windows", "advanced": {}
            }],
            "default_id": "office",
            "rdpc_path": "C:\\Apps\\rdpc.exe",
            "minimize_to_tray": true
        }))
        .unwrap();
        config = config.checked().unwrap();
        assert!(config.groups.is_empty());
        assert!(config.ssh_profiles.is_empty());
        assert_eq!(config.profiles[0].engine, Engine::Activex);
        assert!(config.profiles[0].group_id.is_none());
        assert_eq!((config.default_width, config.default_height), (1366, 768));
        let advanced = &config.profiles[0].advanced;
        assert!(advanced.redirect_clipboard);
        assert!(advanced.redirect_drives);
        assert!(!advanced.redirect_printers);
        assert!(!advanced.redirect_smart_cards);
        assert_eq!((advanced.scale_percent, advanced.color_depth), (100, 32));
        assert!(config.minimize_to_tray);
        assert!(config.silent_start);
        assert_eq!(config.open_shortcut, DEFAULT_OPEN_SHORTCUT);
        config.profiles[0].group_id = Some("work".into());
        assert!(config.clone().checked().is_err());
        config.groups.push(Group {
            id: "work".into(),
            name: "工作".into(),
        });
        assert!(config.checked().is_ok());
    }

    #[test]
    fn persists_custom_defaults_and_resolves_only_missing_profile_dimensions() {
        let config: Config = serde_json::from_value(serde_json::json!({
            "default_width": 1600, "default_height": 900,
            "profiles": [{
                "id": "office", "name": "办公室", "host": "office.example", "port": 3389,
                "user": "", "domain": "", "width": null, "height": null,
                "fullscreen": false, "multimon": false, "engine": "activex",
                "advanced": {"redirect_clipboard": false, "scale_percent": 150, "color_depth": 16}
            }]
        }))
        .unwrap();
        let serialized = serde_json::to_value(config.checked().unwrap()).unwrap();
        assert_eq!(serialized["default_width"], 1600);
        assert_eq!(serialized["default_height"], 900);
        assert!(serialized["profiles"][0]["width"].is_null());
        let config: Config = serde_json::from_value(serialized).unwrap();
        let mut profile = config.profiles[0].clone();
        assert!(!profile.advanced.redirect_clipboard);
        assert_eq!(profile.advanced.scale_percent, 150);
        assert_eq!(profile.advanced.color_depth, 16);
        config.apply_desktop_defaults(&mut profile);
        assert_eq!((profile.width, profile.height), (Some(1600), Some(900)));
        profile.width = Some(100);
        profile.height = Some(8192);
        profile = profile.checked().unwrap();
        config.apply_desktop_defaults(&mut profile);
        assert_eq!((profile.width, profile.height), (Some(100), Some(8192)));
    }

    #[test]
    fn validates_default_desktop_dimensions() {
        for (width, height, valid) in [(200, 8192, true), (199, 768, false), (1366, 8193, false)] {
            let config = Config {
                default_width: width,
                default_height: height,
                ..Config::default()
            };
            assert_eq!(config.checked().is_ok(), valid);
        }
    }

    #[test]
    fn validates_and_prunes_device_local_ssh_settings() {
        let config: Config = serde_json::from_value(serde_json::json!({
            "profiles": [{
                "id": "office", "name": "办公室", "host": "office.example", "port": 3389,
                "user": "alice", "domain": "work", "width": null, "height": null,
                "fullscreen": false, "multimon": false, "engine": "activex", "advanced": {}
            }],
            "ssh_profiles": {
                "office": {"identity_file": "C:\\SSH\\密钥", "certificate_file": "   "},
                "deleted": {"port": 0}
            }
        }))
        .unwrap();
        let mut config = config.checked().unwrap();
        let profile = &config.profiles[0];
        let settings = config.ssh_settings(&profile.id);
        assert_eq!(settings.port, 22);
        assert_eq!(settings.effective_username(profile), "alice");
        assert_eq!(settings.identity_file, "C:\\SSH\\密钥");
        assert!(settings.certificate_file.is_empty());
        assert!(!config.ssh_profiles.contains_key("deleted"));

        for settings in [
            SshSettings {
                port: 0,
                ..SshSettings::default()
            },
            SshSettings {
                username: "alice\n".into(),
                ..SshSettings::default()
            },
            SshSettings {
                username: "用".repeat(129),
                ..SshSettings::default()
            },
            SshSettings {
                identity_file: "密".repeat(1025),
                ..SshSettings::default()
            },
            SshSettings {
                certificate_file: "\0".into(),
                ..SshSettings::default()
            },
        ] {
            config.ssh_profiles.insert("office".into(), settings);
            assert!(config.clone().checked().is_err());
        }
        config.profiles.clear();
        assert!(config.checked().unwrap().ssh_profiles.is_empty());
    }

    #[test]
    fn accepts_legacy_and_ssh_credential_changes_for_the_same_profile() {
        let config: Config = serde_json::from_value(serde_json::json!({
            "profiles": [{
                "id": "office", "name": "Office", "host": "office.example", "port": 3389,
                "user": "alice", "domain": "", "width": null, "height": null,
                "fullscreen": false, "multimon": false, "engine": "activex", "advanced": {}
            }]
        }))
        .unwrap();
        let mut config = config.checked().unwrap();
        let mut changes: Vec<CredentialChange> = serde_json::from_value(serde_json::json!([
            {"action": "remove", "id": "office"},
            {"action": "set", "kind": "ssh", "id": "office", "password": "fixture"}
        ]))
        .unwrap();
        assert!(check_credential_changes(&changes, &config).is_ok());

        config.profiles[0].user.clear();
        assert!(check_credential_changes(&changes, &config).is_err());
        config.ssh_profiles.insert(
            "office".into(),
            SshSettings {
                username: "alice".into(),
                ..SshSettings::default()
            },
        );
        assert!(check_credential_changes(&changes, &config).is_ok());

        changes.push(
            serde_json::from_value(serde_json::json!({
                "action": "remove", "kind": "ssh", "id": "office"
            }))
            .unwrap(),
        );
        assert!(check_credential_changes(&changes, &config).is_err());
    }

    #[test]
    fn filters_missing_and_duplicate_sessions_on_restore() {
        let mut config = Config::default();
        config.profiles.push(
            serde_json::from_value(serde_json::json!({
                "id": "office", "name": "办公室", "host": "office.example", "port": 3389,
                "user": "", "domain": "", "width": null, "height": null,
                "fullscreen": false, "multimon": false, "engine": "activex", "advanced": {}
            }))
            .unwrap(),
        );
        let workspace = checked_workspace(
            Workspace {
                selected_group: "deleted-group".into(),
                session_ids: vec!["deleted-profile".into(), "office".into(), "office".into()],
                active_session: Some("deleted-profile".into()),
                show_sessions: true,
            },
            &config,
        );
        assert_eq!(workspace.selected_group, "all");
        assert_eq!(workspace.session_ids, ["office"]);
        assert_eq!(workspace.active_session.as_deref(), Some("office"));
        assert!(workspace.show_sessions);
    }
}
