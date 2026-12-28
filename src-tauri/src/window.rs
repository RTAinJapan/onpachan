//! 通常表示とコンパクト表示の切り替え、およびウィンドウ位置の記憶。

use tauri::{LogicalSize, Monitor, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

use crate::config::{Bounds, Config, Theme};

const NORMAL_MIN: LogicalSize<f64> = LogicalSize::new(720.0, 420.0);
const COMPACT_MIN: LogicalSize<f64> = LogicalSize::new(200.0, 100.0);

/// 現在の位置を、今の表示モードの設定に書き込む。
pub fn remember<R: Runtime>(window: &WebviewWindow<R>, config: &mut Config) {
    // 最小化・最大化中の位置を覚えると、次回その大きさの通常ウィンドウで開いてしまう。
    if window.is_minimized().unwrap_or(true) || window.is_maximized().unwrap_or(true) {
        return;
    }
    let (Ok(position), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let bounds = Some(Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    });
    if config.compact {
        config.compact_window = bounds;
    } else {
        config.window = bounds;
    }
}

/// `config.compact` に合わせてウィンドウの見た目を変える。
///
/// 位置と大きさは表示モードごとに覚えておいたものに戻す。まだ無ければ今の場所のまま変えない。
pub fn apply<R: Runtime>(window: &WebviewWindow<R>, config: &Config) -> tauri::Result<()> {
    let monitors = window.available_monitors()?;
    let visible = |bounds: &Bounds| monitors.iter().any(|m| overlaps(bounds, m));
    if config.compact {
        window.unmaximize()?;
        window.set_min_size(Some(COMPACT_MIN))?;
        window.set_decorations(false)?;
        window.set_always_on_top(true)?;
    } else {
        window.set_always_on_top(false)?;
        window.set_decorations(true)?;
        window.set_min_size(Some(NORMAL_MIN))?;
    }
    let bounds = if config.compact {
        config.compact_window
    } else {
        config.window
    };
    if let Some(bounds) = bounds.filter(visible) {
        window.set_size(PhysicalSize::new(bounds.width, bounds.height))?;
        window.set_position(PhysicalPosition::new(bounds.x, bounds.y))?;
    }
    Ok(())
}

/// 枠と中身の両方を `theme` の配色にする。
pub fn apply_theme<R: Runtime>(window: &WebviewWindow<R>, theme: Theme) -> tauri::Result<()> {
    window.set_theme(match theme {
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Device => None,
    })
}

/// つかんで動かせる程度に画面内に残っているか。モニターを外した後に画面外で開くのを防ぐ。
fn overlaps(bounds: &Bounds, monitor: &Monitor) -> bool {
    const GRIP: i32 = 40;
    let (position, size) = (monitor.position(), monitor.size());
    bounds.x + bounds.width as i32 > position.x + GRIP
        && bounds.x < position.x + size.width as i32 - GRIP
        && bounds.y + GRIP > position.y
        && bounds.y < position.y + size.height as i32 - GRIP
}
