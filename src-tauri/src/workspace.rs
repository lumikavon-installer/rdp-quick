use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, window::Monitor};

const MAX_FILE_SIZE: u64 = 262_144;
const SAVE_DELAY: Duration = Duration::from_millis(350);
const MAX_SAVE_DELAY: Duration = Duration::from_secs(2);
const MIN_WIDTH: f64 = 650.0;
const MIN_HEIGHT: f64 = 480.0;
const MIN_VISIBLE_WIDTH: i64 = 64;
const MIN_VISIBLE_HEIGHT: i64 = 32;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub selected_group: String,
    pub session_ids: Vec<String>,
    pub active_session: Option<String>,
    pub show_sessions: bool,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            selected_group: "all".into(),
            session_ids: Vec::new(),
            active_session: None,
            show_sessions: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct WindowPlacement {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
    monitor: Option<String>,
    monitor_x: i32,
    monitor_y: i32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedState {
    workspace: Workspace,
    normal_window: Option<WindowPlacement>,
    maximized: bool,
}

struct StoreState {
    saved: SavedState,
    dirty: bool,
    last_change: Instant,
    dirty_since: Instant,
    worker_running: bool,
}

struct SharedStore {
    path: PathBuf,
    state: Mutex<StoreState>,
    restoring: AtomicBool,
    window_event: AtomicU64,
}

pub struct WorkspaceStore {
    shared: Arc<SharedStore>,
}

impl WorkspaceStore {
    pub fn load(path: PathBuf) -> Self {
        let saved = File::open(&path)
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_FILE_SIZE + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_FILE_SIZE {
                    return Err(std::io::Error::other("workspace file exceeds size limit"));
                }
                serde_json::from_slice(&bytes).map_err(std::io::Error::other)
            })
            .unwrap_or_default();
        Self {
            shared: Arc::new(SharedStore {
                path,
                state: Mutex::new(StoreState {
                    saved,
                    dirty: false,
                    last_change: Instant::now(),
                    dirty_since: Instant::now(),
                    worker_running: false,
                }),
                restoring: AtomicBool::new(false),
                window_event: AtomicU64::new(0),
            }),
        }
    }

    pub fn current(&self) -> Workspace {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .saved
            .workspace
            .clone()
    }

    pub fn update(&self, workspace: Workspace) -> Result<Workspace, String> {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut saved = state.saved.clone();
        saved.workspace = workspace.clone();
        write_state(&self.shared.path, &saved).map_err(|error| error.to_string())?;
        state.saved = saved;
        state.dirty = false;
        Ok(workspace)
    }

    pub fn restore_window(&self, window: &WebviewWindow, recover_offscreen: bool) {
        if self.shared.restoring.swap(true, Ordering::AcqRel) {
            return;
        }
        self.shared.window_event.fetch_add(1, Ordering::AcqRel);
        struct RestoreGuard<'a>(&'a AtomicBool);
        impl Drop for RestoreGuard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = RestoreGuard(&self.shared.restoring);
        let saved = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .saved
            .clone();
        let was_maximized = recover_offscreen && window.is_maximized().unwrap_or(false);
        if was_maximized {
            let _ = window.unmaximize();
        }
        let monitors = window.available_monitors().unwrap_or_default();
        let primary = window.primary_monitor().ok().flatten();
        let placement_on_monitor = saved.normal_window.as_ref().and_then(|placement| {
            restore_monitor(placement, &monitors)
                .or(primary.as_ref())
                .or_else(|| monitors.first())
                .map(|monitor| (placement, monitor))
        });
        if let Some((placement, monitor)) = placement_on_monitor {
            let area = monitor.work_area();
            let scale = valid_scale(monitor.scale_factor());
            let ratio = scale / valid_scale(placement.scale);
            let width = ((placement.width as f64 * ratio).round() as u32)
                .max((MIN_WIDTH * scale).ceil() as u32)
                .min(area.size.width.max((MIN_WIDTH * scale).ceil() as u32));
            let height = ((placement.height as f64 * ratio).round() as u32)
                .max((MIN_HEIGHT * scale).ceil() as u32)
                .min(area.size.height.max((MIN_HEIGHT * scale).ceil() as u32));
            let x = area.position.x as i64
                + ((placement.x as i64 - placement.monitor_x as i64) as f64 * ratio).round() as i64;
            let y = area.position.y as i64
                + ((placement.y as i64 - placement.monitor_y as i64) as f64 * ratio).round() as i64;
            let x = x.clamp(
                area.position.x as i64,
                (area.position.x as i64 + area.size.width as i64 - width as i64)
                    .max(area.position.x as i64),
            );
            let y = y.clamp(
                area.position.y as i64,
                (area.position.y as i64 + area.size.height as i64 - height as i64)
                    .max(area.position.y as i64),
            );
            let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
            let _ = window.set_size(PhysicalSize::new(width, height));
            let _ = window.set_position(PhysicalPosition::new(x as i32, y as i32));
        } else if recover_offscreen {
            if let Some(config) = window
                .app_handle()
                .config()
                .app
                .windows
                .iter()
                .find(|config| config.label == window.label())
            {
                let _ = window.set_size(LogicalSize::new(config.width, config.height));
            }
            let _ = window.center();
        }
        if saved.maximized || was_maximized {
            let _ = window.maximize();
        }
    }

    pub fn remember_window(&self, window: &WebviewWindow) {
        let event = self.shared.window_event.fetch_add(1, Ordering::AcqRel) + 1;
        if self.shared.restoring.load(Ordering::Acquire)
            || window.is_visible().ok() != Some(true)
            || window.is_minimized().ok() != Some(false)
            || window.is_fullscreen().ok() != Some(false)
        {
            return;
        }
        let Ok(maximized) = window.is_maximized() else {
            return;
        };
        let placement = if maximized {
            None
        } else {
            let (Ok(position), Ok(inner), Ok(outer), Ok(monitors), Ok(scale)) = (
                window.outer_position(),
                window.inner_size(),
                window.outer_size(),
                window.available_monitors(),
                window.scale_factor(),
            ) else {
                return;
            };
            if inner.width == 0 || inner.height == 0 {
                return;
            }
            let Some(monitor) = overlapping_monitor(position, outer, &monitors) else {
                return;
            };
            let area = monitor.work_area();
            Some(WindowPlacement {
                x: position.x,
                y: position.y,
                width: inner.width,
                height: inner.height,
                scale: valid_scale(scale),
                monitor: monitor.name().cloned(),
                monitor_x: area.position.x,
                monitor_y: area.position.y,
            })
        };
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.shared.restoring.load(Ordering::Acquire)
            || self.shared.window_event.load(Ordering::Acquire) != event
        {
            return;
        }
        state.saved.maximized = maximized;
        if let Some(placement) = placement {
            state.saved.normal_window = Some(placement);
        }
        if !state.dirty {
            state.dirty_since = Instant::now();
        }
        state.dirty = true;
        state.last_change = Instant::now();
        if !state.worker_running {
            state.worker_running = true;
            let shared = Arc::clone(&self.shared);
            std::thread::spawn(move || save_after_idle(shared));
        }
    }

    pub fn flush(&self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.dirty && write_state(&self.shared.path, &state.saved).is_ok() {
            state.dirty = false;
        }
    }
}

fn save_after_idle(shared: Arc<SharedStore>) {
    loop {
        let delay = {
            let mut state = shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !state.dirty {
                state.worker_running = false;
                return;
            }
            let delay = SAVE_DELAY
                .saturating_sub(state.last_change.elapsed())
                .min(MAX_SAVE_DELAY.saturating_sub(state.dirty_since.elapsed()));
            if delay.is_zero() {
                if write_state(&shared.path, &state.saved).is_ok() {
                    state.dirty = false;
                }
                state.worker_running = false;
                return;
            }
            delay
        };
        std::thread::sleep(delay);
    }
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && (0.5..=8.0).contains(&scale) {
        scale
    } else {
        1.0
    }
}

#[cfg(windows)]
pub fn window_has_usable_area(window: &WebviewWindow) -> bool {
    let (Ok(position), Ok(size), Ok(monitors)) = (
        window.outer_position(),
        window.outer_size(),
        window.available_monitors(),
    ) else {
        return false;
    };
    overlapping_monitor(position, size, &monitors).is_some()
}

fn overlapping_monitor(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    monitors: &[Monitor],
) -> Option<&Monitor> {
    monitors
        .iter()
        .filter_map(|monitor| {
            let overlap = visible_overlap(position, size, monitor);
            (overlap > 0).then_some((overlap, monitor))
        })
        .max_by_key(|(overlap, _)| *overlap)
        .map(|(_, monitor)| monitor)
}

fn visible_overlap(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    monitor: &Monitor,
) -> u64 {
    let area = monitor.work_area();
    let x = position.x as i64;
    let y = position.y as i64;
    let left = x.max(area.position.x as i64);
    let top = y.max(area.position.y as i64);
    let right = (x + size.width as i64).min(area.position.x as i64 + area.size.width as i64);
    let bottom = (y + size.height as i64).min(area.position.y as i64 + area.size.height as i64);
    let width = right - left;
    let height = bottom - top;
    if width < MIN_VISIBLE_WIDTH || height < MIN_VISIBLE_HEIGHT {
        return 0;
    }
    width as u64 * height as u64
}

fn restore_monitor<'a>(
    placement: &WindowPlacement,
    monitors: &'a [Monitor],
) -> Option<&'a Monitor> {
    monitors
        .iter()
        .find(|monitor| {
            placement
                .monitor
                .as_ref()
                .is_some_and(|name| monitor.name() == Some(name))
        })
        .or_else(|| {
            overlapping_monitor(
                PhysicalPosition::new(placement.x, placement.y),
                PhysicalSize::new(placement.width, placement.height),
                monitors,
            )
        })
}

fn write_state(path: &Path, state: &SavedState) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(std::io::Error::other("workspace exceeds size limit"));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".workspace-{}-{sequence}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, target: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let target: Vec<u16> = target.as_os_str().encode_wide().chain(Some(0)).collect();
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0x1 | 0x8) } == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}
