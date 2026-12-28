//! 計測結果をエージェントに渡す MCP サーバー (Streamable HTTP, 127.0.0.1 のみ)。

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::serve::Listener;
use chrono::{DateTime, Local, SecondsFormat, TimeZone};
use rmcp::{
    Json, ServerHandler,
    handler::server::wrapper::Parameters,
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Semaphore,
};
use tokio_io_timeout::TimeoutStream;
use tokio_util::sync::CancellationToken;

use crate::{
    audio::{DeviceKind, Status, now_hop},
    balance::{self, Balance, Excerpt, round},
    config::Role,
    engine::{Engine, Track},
    history::{HOP_MS, Metric, Stats, series, stats},
};

const INSTRUCTIONS: &str = "\
onpachan continuously measures the loudness of each audio device the user monitors, so you can advise on mixing \
(for example, the balance between a commentator and game audio on a live stream). It is read-only: it cannot change any volume.

Suggested workflow:
1. get_devices - see which devices are monitored, their role (voice / background / other) and how far back data exists.
2. analyze_voice_balance - find out whether speech is buried by the background or the other way round, when it happened, \
and how much gain change would fix it.
3. get_loudness_summary / get_loudness_timeline - check absolute levels against a delivery target \
(e.g. around -14 LUFS for YouTube, -23 LUFS for EBU R128 broadcast) and see how levels moved over time.

Levels are measured at each device. If a fader after the device (such as in OBS) changes the level before viewers hear it, \
ask the user for that gain and pass it through gains_db. Times are RFC 3339. Data is kept for up to 24 hours while the app is running.";

#[derive(Deserialize, JsonSchema)]
struct RangeParams {
    /// Length of the range in seconds, ending at `end`. Ignored when `start` is given. Default 300, maximum 86400.
    last_seconds: Option<u32>,
    /// Start of the range, RFC 3339 with offset.
    start: Option<String>,
    /// End of the range, RFC 3339 with offset. Default: now.
    end: Option<String>,
}

#[derive(Clone, Copy)]
struct HopRange {
    from: i64,
    to: i64,
}

impl RangeParams {
    fn resolve(&self) -> Result<HopRange, String> {
        let hop = |text: &String| {
            DateTime::parse_from_rfc3339(text)
                .map(|t| t.timestamp_millis() / HOP_MS)
                .map_err(|e| format!("'{text}' is not an RFC 3339 time: {e}"))
        };
        let now = now_hop();
        let to = self
            .end
            .as_ref()
            .map(hop)
            .transpose()?
            .unwrap_or(now)
            .min(now);
        let seconds = self.last_seconds.unwrap_or(300) as i64;
        let from = self
            .start
            .as_ref()
            .map(hop)
            .transpose()?
            .unwrap_or(to - seconds * 1000 / HOP_MS);
        if from >= to {
            return Err("The range is empty: start must be before end, and in the past.".into());
        }
        Ok(HopRange {
            from: from.max(now - 24 * 60 * 60 * 1000 / HOP_MS).min(to - 1),
            to,
        })
    }
}

fn time(hop: i64) -> String {
    let time = Local
        .timestamp_millis_opt(hop * HOP_MS)
        .single()
        .expect("UTC からの変換は一意に決まる");
    time.to_rfc3339_opts(SecondsFormat::Millis, false)
}

fn round1(value: Option<f64>) -> Option<f64> {
    value.map(|v| round(v, 1))
}

fn seconds(hops: usize) -> f64 {
    hops as f64 * HOP_MS as f64 / 1000.0
}

#[derive(Serialize, JsonSchema)]
struct TimeRange {
    start: String,
    end: String,
}

impl From<HopRange> for TimeRange {
    fn from(range: HopRange) -> Self {
        TimeRange {
            start: time(range.from),
            end: time(range.to),
        }
    }
}

#[derive(Serialize, JsonSchema)]
struct Devices {
    now: String,
    devices: Vec<Device>,
}

#[derive(Serialize, JsonSchema)]
struct Device {
    id: String,
    /// The name the user gave it, or `os_name` if they gave none. Use it when talking to the user.
    name: String,
    /// The device name in the operating system.
    os_name: String,
    kind: DeviceKind,
    role: Role,
    status: Status,
    /// Current momentary (400ms) loudness, LUFS. -120 means digital silence. Null while not measuring.
    momentary_lufs: Option<f64>,
    /// Current short-term (3s) loudness, LUFS.
    short_term_lufs: Option<f64>,
    /// Time range for which measurements exist. There may be gaps where the device was unavailable.
    recorded: Option<TimeRange>,
}

#[derive(Deserialize, JsonSchema)]
struct SummaryParams {
    #[serde(flatten)]
    range: RangeParams,
    /// Device ids or exact names. Default: all monitored devices.
    device_ids: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
struct Summary {
    range: TimeRange,
    devices: Vec<DeviceSummary>,
}

#[derive(Serialize, JsonSchema)]
struct DeviceSummary {
    id: String,
    name: String,
    role: Role,
    /// Seconds within the range that were actually measured.
    measured_seconds: f64,
    /// Seconds in which speech was detected on this device. Reliable on a voice device only: music and game audio are sometimes mistaken for speech.
    speech_seconds: f64,
    #[serde(flatten)]
    stats: Stats,
}

#[derive(Deserialize, JsonSchema)]
struct TimelineParams {
    #[serde(flatten)]
    range: RangeParams,
    /// Device ids or exact names. Default: all monitored devices.
    device_ids: Option<Vec<String>>,
    /// Default: short_term.
    metric: Option<Metric>,
    /// Approximate number of values per device, 1-600. Each value averages an equal part of the range. Default 60.
    points: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
struct Timeline {
    /// Time of the first value.
    start: String,
    /// Seconds between values.
    step_seconds: f64,
    metric: Metric,
    devices: Vec<DeviceTimeline>,
}

#[derive(Serialize, JsonSchema)]
struct DeviceTimeline {
    id: String,
    name: String,
    /// LUFS. -120 means digital silence; null means not measured.
    values: Vec<Option<f64>>,
}

#[derive(Deserialize, JsonSchema)]
struct BalanceParams {
    #[serde(flatten)]
    range: RangeParams,
    /// Devices (ids or exact names) carrying the voice. Default: devices with the role `voice`.
    voice_device_ids: Option<Vec<String>>,
    /// Devices (ids or exact names) whose sum is the background. Default: devices with the role `background`.
    background_device_ids: Option<Vec<String>>,
    /// Gain in dB per device (id or exact name) to assume when evaluating, e.g. {"Game": -4}. Use it for faders applied after the device, or to test a change before recommending it.
    gains_db: Option<HashMap<String, f64>>,
    /// Maximum number of problem utterances to return for each direction (voice hard to hear, background buried). Default 10.
    max_excerpts: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
struct BalanceReport {
    range: TimeRange,
    background_devices: Vec<String>,
    /// One report per voice device. Each voice is compared with the background only, not with other voices.
    voices: Vec<VoiceReport>,
}

#[derive(Serialize, JsonSchema)]
struct VoiceReport {
    device_id: String,
    device_name: String,
    /// Null if no speech overlapping with background measurements was found in the range.
    balance: Option<Balance>,
    /// The worst utterances judged voice_buried / voice_marginal and background_buried, in chronological order.
    problem_excerpts: Vec<TimedExcerpt>,
}

#[derive(Serialize, JsonSchema)]
struct TimedExcerpt {
    start: String,
    duration_seconds: f64,
    #[serde(flatten)]
    excerpt: Excerpt,
}

#[derive(Clone)]
struct Server {
    engine: Arc<Engine>,
    version: String,
}

/// `keys` (ID か名前) に一致するデバイス。`keys` が無ければ `default` を満たすもの。
fn select(
    engine: &Engine,
    keys: Option<&[String]>,
    default: impl Fn(&Track) -> bool,
) -> Result<Vec<Track>, String> {
    let tracks = engine.tracks();
    let Some(keys) = keys else {
        return Ok(tracks.into_iter().filter(default).collect());
    };
    if let Some(unknown) = keys
        .iter()
        .find(|key| !tracks.iter().any(|t| t.device.is_called(key)))
    {
        let known: Vec<_> = tracks.iter().map(|t| t.device.display_name()).collect();
        return Err(format!(
            "'{unknown}' is not monitored. Monitored devices: {known:?}"
        ));
    }
    Ok(tracks
        .into_iter()
        .filter(|t| keys.iter().any(|key| t.device.is_called(key)))
        .collect())
}

/// 同時に走らせる集計の数。24 時間分を集計すると、履歴の写しだけで 1 台あたり約 30MB 使う。
static ANALYSES: Semaphore = Semaphore::const_new(2);

/// 長い範囲の集計は 1 秒近くかかり得るので、非同期ランタイムを塞がないようにする。
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Json<T>, String> {
    let permit = ANALYSES.acquire().await.map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        // 応答を待たずに切断されても集計は最後まで走るので、枠は集計の側で持つ。
        let _permit = permit;
        work()
    })
    .await
    .map_err(|e| e.to_string())?
    .map(Json)
}

#[tool_router]
impl Server {
    #[tool(
        description = "List monitored audio devices with their role, current loudness and the time range for which measurements exist.",
        annotations(read_only_hint = true)
    )]
    async fn get_devices(&self) -> Result<Json<Devices>, String> {
        let devices = self.engine.tracks().into_iter().map(|track| {
            let (momentary, short_term) = track.current();
            let status = track.status();
            let history = track.shared.history.lock().unwrap();
            let recorded = (!history.is_empty()).then(|| {
                HopRange {
                    from: history.first(),
                    to: history.end(),
                }
                .into()
            });
            drop(history);
            Device {
                name: track.device.display_name().into(),
                id: track.device.id,
                os_name: track.device.name,
                kind: track.device.kind,
                role: track.device.role,
                status,
                momentary_lufs: round1(momentary),
                short_term_lufs: round1(short_term),
                recorded,
            }
        });
        Ok(Json(Devices {
            now: time(now_hop()),
            devices: devices.collect(),
        }))
    }

    #[tool(
        description = "Loudness statistics per device over a time range: integrated loudness, loudness range, maximum momentary/short-term loudness, true peak, and seconds of detected speech.",
        annotations(read_only_hint = true)
    )]
    async fn get_loudness_summary(
        &self,
        Parameters(params): Parameters<SummaryParams>,
    ) -> Result<Json<Summary>, String> {
        let engine = self.engine.clone();
        blocking(move || {
            let range = params.range.resolve()?;
            let devices = select(&engine, params.device_ids.as_deref(), |_| true)?
                .into_iter()
                .map(|track| {
                    let points = track
                        .shared
                        .history
                        .lock()
                        .unwrap()
                        .range(range.from, range.to);
                    let stats = stats(&points);
                    DeviceSummary {
                        name: track.device.display_name().into(),
                        id: track.device.id,
                        role: track.device.role,
                        measured_seconds: seconds(points.iter().flatten().count()),
                        speech_seconds: round(balance::speech_seconds(&points), 1),
                        stats: Stats {
                            integrated_lufs: round1(stats.integrated_lufs),
                            loudness_range_lu: round1(stats.loudness_range_lu),
                            max_momentary_lufs: round1(stats.max_momentary_lufs),
                            max_short_term_lufs: round1(stats.max_short_term_lufs),
                            max_true_peak_dbtp: round1(stats.max_true_peak_dbtp),
                        },
                    }
                });
            Ok(Summary {
                range: range.into(),
                devices: devices.collect(),
            })
        })
        .await
    }

    #[tool(
        description = "Loudness over time per device, on a time axis shared by all devices.",
        annotations(read_only_hint = true)
    )]
    async fn get_loudness_timeline(
        &self,
        Parameters(params): Parameters<TimelineParams>,
    ) -> Result<Json<Timeline>, String> {
        let engine = self.engine.clone();
        blocking(move || {
            let range = params.range.resolve()?;
            let metric = params.metric.unwrap_or_default();
            let points = params.points.unwrap_or(60).clamp(1, 600) as i64;
            let step = (range.to - range.from + points - 1) / points;
            let devices = select(&engine, params.device_ids.as_deref(), |_| true)?
                .into_iter()
                .map(|track| {
                    let values = series(
                        &track.shared.history.lock().unwrap(),
                        metric,
                        range.from,
                        range.to,
                        step,
                    );
                    DeviceTimeline {
                        name: track.device.display_name().into(),
                        id: track.device.id,
                        values: values.into_iter().map(round1).collect(),
                    }
                });
            Ok(Timeline {
                start: time(range.from),
                step_seconds: seconds(step as usize),
                metric,
                devices: devices.collect(),
            })
        })
        .await
    }

    #[tool(
        description = "Detect speech on the voice device(s) and judge, utterance by utterance, whether it is buried by the background (game/music) or the background is buried by the voice. Compares frequency bands (ANSI S3.5 Speech Intelligibility Index), not just overall loudness. Returns time shares per verdict, problem excerpts with timestamps, a what-if table of background gains, and the largest background gain that keeps speech clear.",
        annotations(read_only_hint = true)
    )]
    async fn analyze_voice_balance(
        &self,
        Parameters(params): Parameters<BalanceParams>,
    ) -> Result<Json<BalanceReport>, String> {
        let engine = self.engine.clone();
        blocking(move || analyze_voice_balance(&engine, params)).await
    }
}

fn analyze_voice_balance(engine: &Engine, params: BalanceParams) -> Result<BalanceReport, String> {
    let range = params.range.resolve()?;
    let voices = select(engine, params.voice_device_ids.as_deref(), |t| {
        t.device.role == Role::Voice
    })?;
    let backgrounds = select(engine, params.background_device_ids.as_deref(), |t| {
        t.device.role == Role::Background
    })?;
    for (tracks, role, param) in [
        (&voices, "voice", "voice_device_ids"),
        (&backgrounds, "background", "background_device_ids"),
    ] {
        if tracks.is_empty() {
            return Err(format!(
                "No device has the role '{role}'. Ask the user to set it in onpachan, or pass {param} (see get_devices)."
            ));
        }
    }
    if let Some(both) = voices
        .iter()
        .find(|v| backgrounds.iter().any(|b| b.device.id == v.device.id))
    {
        return Err(format!(
            "'{}' cannot be both voice and background.",
            both.device.display_name()
        ));
    }
    let gains = params.gains_db.unwrap_or_default();
    if let Some(unknown) = gains.keys().find(|key| {
        !voices
            .iter()
            .chain(&backgrounds)
            .any(|t| t.device.is_called(key))
    }) {
        return Err(format!(
            "gains_db: '{unknown}' is not one of the analyzed devices."
        ));
    }
    let gain = |track: &Track| {
        gains
            .iter()
            .find(|(key, _)| track.device.is_called(key))
            .map_or(0.0, |(_, gain)| *gain)
    };

    let points = |track: &Track| {
        track
            .shared
            .history
            .lock()
            .unwrap()
            .range(range.from, range.to)
    };
    let background_points: Vec<_> = backgrounds.iter().map(points).collect();
    let background_gains: Vec<_> = backgrounds.iter().map(gain).collect();
    let voices = voices.iter().map(|voice| {
        let mut balance = balance::analyze(
            &points(voice),
            &background_points,
            gain(voice),
            &background_gains,
            params.max_excerpts.unwrap_or(10),
        );
        let mut excerpts = balance
            .as_mut()
            .map(|b| std::mem::take(&mut b.excerpts))
            .unwrap_or_default();
        excerpts.sort_by_key(|e| e.from);
        VoiceReport {
            device_id: voice.device.id.clone(),
            device_name: voice.device.display_name().into(),
            balance,
            problem_excerpts: excerpts
                .into_iter()
                .map(|excerpt| TimedExcerpt {
                    start: time(range.from + excerpt.from as i64),
                    duration_seconds: seconds(excerpt.to - excerpt.from),
                    excerpt,
                })
                .collect(),
        }
    });
    Ok(BalanceReport {
        range: range.into(),
        voices: voices.collect(),
        background_devices: backgrounds
            .iter()
            .map(|t| t.device.display_name().into())
            .collect(),
    })
}

#[tool_handler]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("onpachan", &self.version))
            .with_instructions(INSTRUCTIONS)
    }
}

/// 待ち受け中のサーバー。破棄すると停止する。
struct Listening {
    port: u16,
    stop: CancellationToken,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

pub struct McpServer {
    version: String,
    listening: tokio::sync::Mutex<Option<Listening>>,
    error: Mutex<Option<String>>,
}

impl McpServer {
    /// `version` は、クライアントに伝えるアプリのバージョン。
    pub fn new(version: String) -> Self {
        Self {
            version,
            listening: Default::default(),
            error: Default::default(),
        }
    }

    /// 待ち受けられていなければその理由。
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap().clone()
    }

    /// 設定されたポートで待ち受けている状態にする。すでにそうなっていれば何もしない。
    pub async fn listen(&self, engine: &Arc<Engine>) {
        let mut listening = self.listening.lock().await;
        let port = engine.config().0.mcp_port;
        if listening.as_ref().is_some_and(|l| l.port == port) {
            return;
        }
        *listening = None;
        let result = serve(engine.clone(), self.version.clone(), port).await;
        *self.error.lock().unwrap() = result.as_ref().err().map(|e| e.to_string());
        *listening = result.ok();
    }
}

/// 使われないまま開きっぱなしの接続を閉じるリスナー。
///
/// 接続を閉じ忘れるクライアントがいても、接続とポートがたまり続けないようにする。
struct IdleClosing(TcpListener);

const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

impl Listener for IdleClosing {
    type Io = Pin<Box<TimeoutStream<TcpStream>>>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (stream, address) = Listener::accept(&mut self.0).await;
        let mut stream = TimeoutStream::new(stream);
        stream.set_read_timeout(Some(IDLE_TIMEOUT));
        stream.set_write_timeout(Some(IDLE_TIMEOUT));
        (Box::pin(stream), address)
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

async fn serve(engine: Arc<Engine>, version: String, port: u16) -> io::Result<Listening> {
    let listener = IdleClosing(TcpListener::bind(("127.0.0.1", port)).await?);
    let token = CancellationToken::new();
    let service = StreamableHttpService::new(
        move || {
            Ok(Server {
                engine: engine.clone(),
                version: version.clone(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        // セッションを持たないので、アプリを再起動してもクライアントは接続し直さずに使い続けられる。
        // Origin の検証は、ブラウザで開いた Web ページから読まれるのを防ぐため。
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_cancellation_token(token.child_token())
            .enforce_origin_validation(),
    );
    let router = axum::Router::new().route_service("/mcp", service);
    let shutdown = token.clone().cancelled_owned();
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router)
            .with_graceful_shutdown(shutdown)
            .await
        {
            eprintln!("MCP server stopped: {error}");
        }
    });
    Ok(Listening { port, stop: token })
}
