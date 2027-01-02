mod audio;
mod balance;
mod config;
mod engine;
mod history;
mod mcp;
mod meter;
mod window;

use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use audio::DeviceInfo;
use config::{Config, Theme};
use engine::{Chart, Engine, Live, ViewSettings};
use mcp::McpServer;
use serde::Serialize;
use tauri::{Manager, State, WebviewWindow, WindowEvent};

#[derive(Serialize)]
struct AppState {
    config: Config,
    /// 設定ファイルに書き込めない理由。
    config_error: Option<String>,
    /// MCP サーバーが待ち受けられない理由。
    mcp_error: Option<String>,
}

type EngineState<'a> = State<'a, Arc<Engine>>;

/// 画面が健全に動いているかを見張るための記録。
struct UiHealth {
    /// 最後に状態を取りに来た時刻。
    last_seen: Instant,
    /// 本体との通信が、メモリーの漏れる予備の経路に切り替わっている。
    leaking: bool,
}

/// これだけ画面からの呼び出しが途絶えたら、描画プロセスが落ちたとみなす。
/// ウィンドウが隠れている間は、画面側のタイマーが 1 分に 1 回まで間引かれる。
const UI_TIMEOUT: Duration = Duration::from_secs(90);

/// 予備の経路から戻すために読み込み直す間隔。元の経路が使えない環境で、繰り返し読み込み直さないようにする。
const LEAK_RELOAD_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// つけっぱなしでも止まったままにならないよう、定期的に見回って立て直す。
fn keep_alive(window: &WebviewWindow) {
    let engine = window.state::<Arc<Engine>>();
    let ui = window.state::<Mutex<UiHealth>>();
    let mut last_leak_reload: Option<Instant> = None;
    loop {
        thread::sleep(Duration::from_secs(10));
        // ほかのアプリがポートを使っていて待ち受けられなかった場合は、空いたら始める。
        tauri::async_runtime::block_on(window.state::<McpServer>().listen(&engine));

        let mut ui = ui.lock().unwrap();
        // 描画プロセスが落ちると、計測は続いていても画面は死んだままになる。
        let dead = ui.last_seen.elapsed() > UI_TIMEOUT;
        let leaking =
            ui.leaking && last_leak_reload.is_none_or(|t| t.elapsed() > LEAK_RELOAD_INTERVAL);
        if !dead && !leaking {
            continue;
        }
        if leaking {
            last_leak_reload = Some(Instant::now());
            eprintln!("the window fell back to a leaking channel; reloading it");
        } else {
            eprintln!("the window stopped responding; reloading it");
        }
        ui.last_seen = Instant::now();
        if let Err(error) = window.reload() {
            eprintln!("cannot reload the window: {error}");
        }
    }
}

#[tauri::command]
fn app_state(
    engine: EngineState,
    mcp: State<McpServer>,
    ui: State<Mutex<UiHealth>>,
    request: tauri::ipc::Request,
) -> AppState {
    // Tauri は本体との通信に一度でも失敗すると、以後ずっと予備の経路 (postMessage) を使う。
    // WebView2 では、その経路は応答のたびに描画プロセスのメモリーを増やし続ける。
    // このヘッダーは通常の経路にだけ付く。
    *ui.lock().unwrap() = UiHealth {
        last_seen: Instant::now(),
        leaking: !request.headers().contains_key("tauri-callback"),
    };
    let (config, config_error) = engine.config();
    AppState {
        config,
        config_error,
        mcp_error: mcp.error(),
    }
}

#[tauri::command(async)]
fn list_devices() -> Result<Vec<DeviceInfo>, String> {
    audio::list_devices().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn add_device(engine: EngineState, device: DeviceInfo) {
    engine.add_device(device);
}

#[tauri::command]
fn remove_device(engine: EngineState, id: &str) {
    engine.remove_device(id);
}

#[tauri::command]
fn link_mic(engine: EngineState, id: &str, mic: DeviceInfo) {
    engine.link_mic(id, mic);
}

#[tauri::command]
fn unlink_mic(engine: EngineState, id: &str, mic_id: &str) {
    engine.unlink_mic(id, mic_id);
}

#[tauri::command]
fn set_mic_label(engine: EngineState, id: &str, mic_id: &str, label: &str) {
    engine.set_mic_label(id, mic_id, label);
}

#[tauri::command]
fn set_label(engine: EngineState, id: &str, label: &str) {
    engine.set_label(id, label);
}

#[tauri::command]
fn set_view(engine: EngineState, view: ViewSettings) {
    engine.set_view(view);
}

#[tauri::command]
fn set_theme(engine: EngineState, window: WebviewWindow, theme: Theme) -> Result<(), String> {
    engine.update(|config| config.theme = theme);
    window::apply_theme(&window, theme).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_threshold(engine: EngineState, lufs: f64) {
    engine.update(|config| config.threshold_lufs = lufs);
}

#[tauri::command]
async fn set_mcp_port(
    engine: EngineState<'_>,
    mcp: State<'_, McpServer>,
    port: u16,
) -> Result<(), ()> {
    engine.update(|config| config.mcp_port = port);
    mcp.listen(engine.inner()).await;
    Ok(())
}

#[tauri::command]
fn set_compact(engine: EngineState, window: WebviewWindow, compact: bool) -> Result<(), String> {
    let config = engine.update(|config| {
        window::remember(&window, config);
        config.compact = compact;
        config.clone()
    });
    window::apply(&window, &config).map_err(|e| e.to_string())
}

#[tauri::command]
fn live(engine: EngineState) -> Vec<Live> {
    engine.live()
}

#[tauri::command(async)]
fn chart(engine: EngineState) -> Chart {
    engine.chart()
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            app_state,
            list_devices,
            add_device,
            remove_device,
            link_mic,
            unlink_mic,
            set_mic_label,
            set_label,
            set_view,
            set_theme,
            set_threshold,
            set_mcp_port,
            set_compact,
            live,
            chart
        ])
        .setup(|app| {
            let engine = Arc::new(Engine::new(config::default_path()?));
            let config = engine.config().0;
            app.manage(engine.clone());
            app.manage(McpServer::new(app.package_info().version.to_string()));
            app.manage(Mutex::new(UiHealth {
                last_seen: Instant::now(),
                leaking: false,
            }));

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                handle.state::<McpServer>().listen(&engine).await;
            });

            let window = app
                .get_webview_window("main")
                .expect("tauri.conf.json で定義している");
            window::apply(&window, &config)?;
            window::apply_theme(&window, config.theme)?;
            window.show()?;
            thread::spawn(move || keep_alive(&window));
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event
                && let Some(window) = window.get_webview_window(window.label())
            {
                window
                    .state::<Arc<Engine>>()
                    .update(|config| window::remember(&window, config));
            }
        })
        .run(tauri::generate_context!())
        .expect("ウィンドウを作成できない");
}
