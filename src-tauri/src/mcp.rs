//! 計測結果をエージェントに渡す MCP サーバー (Streamable HTTP, 127.0.0.1 のみ)。

use std::{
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
    audio::{DeviceKind, Shared, Status, now_hop},
    balance::{self, Analysis, Excerpt, round},
    engine::{Engine, Mic, Track},
    history::{HOP_MS, Metric, Stats, series, stats},
};

const INSTRUCTIONS: &str = "\
onpachan continuously measures the loudness of each audio device the user monitors, so you can advise on mixing \
(for example, whether a commentator is losing to the game audio on a live stream). It is read-only: it cannot change any volume.

A monitored device usually carries the output after mixing (game, sound effects and voices together). The user can link to it the \
microphones that went into that mix. A microphone is only used to tell when that person speaks.

Suggested workflow:
1. get_devices - see which devices are monitored, which microphones are linked and how far back data exists.
2. analyze_voice_balance - find out whether the mix gets louder while each person speaks. \
If it rises clearly, the voice is not losing to the rest.
3. get_loudness_summary / get_loudness_timeline - check the mix against a delivery target \
(e.g. around -14 LUFS for YouTube, -23 LUFS for EBU R128 broadcast) and see how levels moved over time.

Ducking, or a compressor or limiter on the mix, makes the mix rise less than the voice deserves, and so does a delay of more than \
about 0.3 s between microphone and mix. Ask the user about them before calling a voice buried. \
Times are RFC 3339. Data is kept for up to 24 hours while the app is running.";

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

/// 記録がある期間。
fn recorded(shared: &Shared) -> Option<TimeRange> {
    let history = shared.history.lock().unwrap();
    let range = HopRange {
        from: history.first(),
        to: history.end(),
    };
    (!history.is_empty()).then(|| range.into())
}

impl From<Mic> for Microphone {
    fn from(mic: Mic) -> Self {
        Microphone {
            status: mic.shared.status(),
            recorded: recorded(&mic.shared),
            name: mic.config.display_name().into(),
            os_name: mic.config.name,
        }
    }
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
    status: Status,
    /// Current momentary (400ms) loudness, LUFS. -120 means digital silence. Null while not measuring.
    momentary_lufs: Option<f64>,
    /// Current short-term (3s) loudness, LUFS.
    short_term_lufs: Option<f64>,
    /// Time range for which measurements exist. There may be gaps where the device was unavailable.
    recorded: Option<TimeRange>,
    /// Microphones linked by the user: voices that are part of this device's sound.
    microphones: Vec<Microphone>,
}

#[derive(Serialize, JsonSchema)]
struct Microphone {
    name: String,
    /// The device name in the operating system.
    os_name: String,
    status: Status,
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
    /// Seconds within the range that were actually measured.
    measured_seconds: f64,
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
    /// Device ids or exact names. Default: all monitored devices with linked microphones.
    device_ids: Option<Vec<String>>,
    /// Maximum number of utterances to return for each direction (voice losing, everything else buried). Default 10.
    max_excerpts: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
struct BalanceReport {
    range: TimeRange,
    /// One report per microphone linked to each device.
    reports: Vec<VoiceReport>,
}

#[derive(Serialize, JsonSchema)]
struct VoiceReport {
    /// Name of the monitored device: the mix.
    device: String,
    microphone: String,
    #[serde(flatten)]
    analysis: Analysis,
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

/// 同時に走らせる集計の数。24 時間分を集計すると、履歴の写しだけで、マイクも含めて 1 台あたり約 7MB 使う。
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
        description = "List monitored audio devices with their linked microphones, current loudness and the time range for which measurements exist.",
        annotations(read_only_hint = true)
    )]
    async fn get_devices(&self) -> Result<Json<Devices>, String> {
        let devices = self.engine.tracks().into_iter().map(|track| {
            let (momentary, short_term) = track.current();
            Device {
                name: track.device.display_name().into(),
                id: track.device.id,
                os_name: track.device.name,
                kind: track.device.kind,
                status: track.shared.status(),
                momentary_lufs: round1(momentary),
                short_term_lufs: round1(short_term),
                recorded: recorded(&track.shared),
                microphones: track.mics.into_iter().map(Microphone::from).collect(),
            }
        });
        Ok(Json(Devices {
            now: time(now_hop()),
            devices: devices.collect(),
        }))
    }

    #[tool(
        description = "Loudness statistics per device over a time range: integrated loudness, loudness range, maximum momentary/short-term loudness, and true peak.",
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
                        measured_seconds: seconds(points.iter().flatten().count()),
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
        description = "Judge whether each voice holds its own in the mix. Uses the linked microphone only to tell when that person speaks, and compares the loudness (LUFS) of the monitored device during speech with the closest moments when nobody speaks: a clear rise means the voice is not losing. Returns the overall verdict and rise, time shares per verdict, and the worst utterances with timestamps.",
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
    let tracks = select(engine, params.device_ids.as_deref(), |t| !t.mics.is_empty())?;
    let unlinked = tracks.iter().find(|t| t.mics.is_empty());
    if tracks.is_empty() || unlinked.is_some() {
        let device = unlinked.map_or("any monitored device".into(), |t| {
            format!("'{}'", t.device.display_name())
        });
        return Err(format!(
            "No microphone is linked to {device}. Ask the user to link the microphones that are part of the mix in onpachan's settings."
        ));
    }

    let points = |shared: &Shared| {
        let history = shared.history.lock().unwrap();
        history.range(range.from, range.to)
    };
    let max_excerpts = params.max_excerpts.unwrap_or(10);
    let mut reports = Vec::new();
    for track in &tracks {
        let mix = points(&track.shared);
        let voices: Vec<_> = track.mics.iter().map(|mic| points(&mic.shared)).collect();
        for (i, mic) in track.mics.iter().enumerate() {
            let others: Vec<_> = (0..voices.len())
                .filter(|j| *j != i)
                .map(|j| voices[j].as_slice())
                .collect();
            let mut analysis = balance::analyze(&mix, &voices[i], &others, max_excerpts);
            let mut excerpts = std::mem::take(&mut analysis.excerpts);
            excerpts.sort_by_key(|e| e.from);
            reports.push(VoiceReport {
                device: track.device.display_name().into(),
                microphone: mic.config.display_name().into(),
                analysis,
                problem_excerpts: excerpts
                    .into_iter()
                    .map(|excerpt| TimedExcerpt {
                        start: time(range.from + excerpt.from as i64),
                        duration_seconds: seconds(excerpt.to - excerpt.from),
                        excerpt,
                    })
                    .collect(),
            });
        }
    }
    Ok(BalanceReport {
        range: range.into(),
        reports,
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
