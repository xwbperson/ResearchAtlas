use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{LogicalSize, Manager, PhysicalPosition, Window, WindowEvent};

#[derive(Clone, Deserialize, Serialize)]
struct Placement {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
    maximized: bool,
}

impl Placement {
    fn valid(&self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && (400.0..=10_000.0).contains(&self.width)
            && (300.0..=10_000.0).contains(&self.height)
    }
}

#[derive(Default)]
pub(crate) struct WindowState(Mutex<Option<Placement>>);

fn config_file(window: &Window) -> Option<PathBuf> {
    window
        .app_handle()
        .path()
        .app_config_dir()
        .ok()
        .map(|path| path.join("window-state.json"))
}

fn current_placement(window: &Window) -> Option<Placement> {
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok()?;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let placement = Placement {
        x: position.x,
        y: position.y,
        width: f64::from(size.width) / scale,
        height: f64::from(size.height) / scale,
        maximized: false,
    };
    placement.valid().then_some(placement)
}

pub(crate) fn restore(window: &Window) {
    let saved = config_file(window)
        .and_then(|file| fs::read(file).ok())
        .and_then(|bytes| serde_json::from_slice::<Placement>(&bytes).ok())
        .filter(Placement::valid);
    let mut maximize = false;
    if let Some(saved) = saved {
        let monitors = window.available_monitors().unwrap_or_default();
        let original_monitor = monitors.iter().find(|monitor| {
            let area = monitor.work_area();
            let x = i64::from(saved.x);
            let y = i64::from(saved.y);
            let left = i64::from(area.position.x);
            let top = i64::from(area.position.y);
            let right = left + i64::from(area.size.width);
            let bottom = top + i64::from(area.size.height);
            x >= left - 32 && x < right - 120 && y >= top - 32 && y < bottom - 40
        });
        let fallback_monitor = window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| window.primary_monitor().ok().flatten());
        if let Some(monitor) = original_monitor.or(fallback_monitor.as_ref()) {
            if original_monitor.is_some() {
                let _ = window.set_position(PhysicalPosition::new(saved.x, saved.y));
            }
            let scale = monitor.scale_factor();
            if scale.is_finite() && scale > 0.0 {
                let area = monitor.work_area();
                let max_width = (f64::from(area.size.width) / scale - 32.0).max(1024.0);
                let max_height = (f64::from(area.size.height) / scale - 32.0).max(700.0);
                let _ = window.set_size(LogicalSize::new(
                    saved.width.min(max_width),
                    saved.height.min(max_height),
                ));
            }
            if original_monitor.is_none() {
                let area = monitor.work_area();
                if let Ok(size) = window.outer_size() {
                    let x = i64::from(area.position.x)
                        + i64::from(area.size.width.saturating_sub(size.width) / 2);
                    let y = i64::from(area.position.y)
                        + i64::from(area.size.height.saturating_sub(size.height) / 2);
                    let x = x.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                    let y = y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                }
            }
            maximize = saved.maximized;
        }
    }

    let mut placement = current_placement(window);
    if let Some(current) = &mut placement {
        current.maximized = maximize;
    }
    if let Ok(mut state) = window.state::<WindowState>().0.lock() {
        *state = placement;
    }
    if maximize {
        let _ = window.maximize();
    }
}

fn update(window: &Window) {
    if window.is_minimized().unwrap_or(true) {
        return;
    }
    let Ok(maximized) = window.is_maximized() else {
        return;
    };
    let placement = if maximized {
        None
    } else {
        current_placement(window)
    };
    if let Ok(mut state) = window.state::<WindowState>().0.lock() {
        if maximized {
            if let Some(current) = state.as_mut() {
                current.maximized = true;
            }
        } else if placement.is_some() {
            *state = placement;
        }
    }
}

fn save(window: &Window) -> std::io::Result<()> {
    let Some(file) = config_file(window) else {
        return Ok(());
    };
    let window_state = window.state::<WindowState>();
    let Ok(state) = window_state.0.lock() else {
        return Ok(());
    };
    let Some(placement) = state.as_ref() else {
        return Ok(());
    };
    let Some(parent) = file.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut temporary, placement)?;
    temporary.as_file().sync_all()?;
    temporary.persist(file).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn handle_event(window: &Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    match event {
        WindowEvent::Moved(_)
        | WindowEvent::Resized(_)
        | WindowEvent::ScaleFactorChanged { .. } => {
            update(window);
        }
        WindowEvent::CloseRequested { .. } => {
            update(window);
            if let Err(error) = save(window) {
                eprintln!("无法保存窗口位置：{error}");
            }
        }
        WindowEvent::Destroyed => {
            if let Err(error) = save(window) {
                eprintln!("无法保存窗口位置：{error}");
            }
        }
        _ => {}
    }
}
