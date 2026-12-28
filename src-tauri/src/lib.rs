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
use config::{Config, Role};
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

/// 画面から最後に状態を取りに来た時刻。
struct LastSeen(Mutex<Instant>);

/// これだけ画面からの呼び出しが途絶えたら、描画プロセスが落ちたとみなす。
/// ウィンドウが隠れている間は、画面側のタイマーが 1 分に 1 回まで間引かれる。
const UI_TIMEOUT: Duration = Duration::from_secs(90);

/// つけっぱなしでも止まったままにならないよう、定期的に見回って立て直す。
fn keep_alive(window: &WebviewWindow) {
    let engine = window.state::<Arc<Engine>>();
    let last_seen = window.state::<LastSeen>();
    loop {
        thread::sleep(Duration::from_secs(10));
        // ほかのアプリがポートを使っていて待ち受けられなかった場合は、空いたら始める。
        tauri::async_runtime::block_on(window.state::<McpServer>().listen(&engine));
        // 描画プロセスが落ちると、計測は続いていても画面は死んだままになる。
        let mut last_seen = last_seen.0.lock().unwrap();
        if last_seen.elapsed() > UI_TIMEOUT {
            *last_seen = Instant::now();
            if let Err(error) = window.reload() {
                eprintln!("cannot reload the window: {error}");
            }
        }
    }
}

#[tauri::command]
fn app_state(engine: EngineState, mcp: State<McpServer>, last_seen: State<LastSeen>) -> AppState {
    *last_seen.0.lock().unwrap() = Instant::now();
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
fn set_role(engine: EngineState, id: &str, role: Role) {
    engine.set_role(id, role);
}

#[tauri::command]
fn set_view(engine: EngineState, view: ViewSettings) {
    engine.set_view(view);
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
            set_role,
            set_view,
            set_mcp_port,
            set_compact,
            live,
            chart
        ])
        .setup(|app| {
            let engine = Arc::new(Engine::new(config::default_path()?));
            let config = engine.config().0;
            app.manage(engine.clone());
            app.manage(McpServer::default());
            app.manage(LastSeen(Mutex::new(Instant::now())));

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                handle.state::<McpServer>().listen(&engine).await;
            });

            let window = app
                .get_webview_window("main")
                .expect("tauri.conf.json で定義している");
            window::apply(&window, &config)?;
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
