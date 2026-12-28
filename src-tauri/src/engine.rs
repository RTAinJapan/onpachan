//! 監視対象のデバイス・履歴・設定をまとめて持つ、UI と MCP の共通の窓口。

use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

use crate::{
    audio::{DeviceInfo, Monitor, Shared, Status, now_hop},
    balance::{self, round},
    config::{self, Config, DeviceConfig, Language, Layout, MAX_DEVICES, MAX_MICS, MicConfig},
    history::{
        HOP_MS, History, MOMENTARY_HOPS, Metric, RETENTION_HOPS, SHORT_TERM_HOPS, Stats, series,
        stats,
    },
};

/// 監視を外した後も履歴を残しておく台数。
const MAX_PARKED: usize = 8;
/// グラフ 1 本あたりのおおよその点数。
const CHART_POINTS: i64 = 600;

pub struct Engine {
    path: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    config: Config,
    save_error: Option<String>,
    /// 監視対象と、それに紐づけたマイク。
    monitors: HashMap<String, Monitor>,
    /// 監視を外したデバイスの履歴。誤って外しても、戻せば続きから見られるように残す。
    parked: HashMap<String, History>,
}

/// 監視中のデバイス 1 つ分の参照。
pub struct Track {
    pub device: DeviceConfig,
    pub shared: Arc<Shared>,
    pub mics: Vec<Mic>,
}

pub struct Mic {
    pub config: MicConfig,
    pub shared: Arc<Shared>,
}

#[derive(Serialize)]
pub struct Live {
    id: String,
    status: Status,
    momentary: Option<f64>,
    short_term: Option<f64>,
    mics: Vec<LiveMic>,
}

#[derive(Serialize)]
struct LiveMic {
    id: String,
    status: Status,
    speaking: bool,
}

#[derive(Serialize)]
pub struct Chart {
    start_ms: i64,
    step_ms: i64,
    end_ms: i64,
    tracks: Vec<ChartTrack>,
}

#[derive(Serialize)]
struct ChartTrack {
    id: String,
    values: Vec<Option<f64>>,
    stats: Stats,
}

/// UI から変更できる表示設定。
#[derive(Deserialize)]
pub struct ViewSettings {
    language: Language,
    range_seconds: u32,
    metric: Metric,
    layout: Layout,
}

impl Engine {
    pub fn new(path: PathBuf) -> Self {
        let (config, written) = config::load(&path);
        let save_error = describe_error(&path, written);
        let mut inner = Inner {
            config,
            save_error,
            monitors: HashMap::new(),
            parked: HashMap::new(),
        };
        inner.sync_monitors();
        Engine {
            path,
            inner: Mutex::new(inner),
        }
    }

    /// 現在の設定と、保存に失敗していればその理由。
    pub fn config(&self) -> (Config, Option<String>) {
        let inner = self.inner.lock().unwrap();
        (inner.config.clone(), inner.save_error.clone())
    }

    /// 設定を変更して保存する。
    pub fn update<T>(&self, change: impl FnOnce(&mut Config) -> T) -> T {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.config.clone();
        let result = change(&mut inner.config);
        if inner.config != before {
            inner.sync_monitors();
            inner.save_error = describe_error(&self.path, config::save(&self.path, &inner.config));
        }
        result
    }

    pub fn set_view(&self, view: ViewSettings) {
        self.update(|config| {
            config.language = view.language;
            config.range_seconds = view.range_seconds;
            config.metric = view.metric;
            config.layout = view.layout;
        });
    }

    pub fn add_device(&self, device: DeviceInfo) {
        self.update(|config| {
            let devices = &mut config.devices;
            if devices.len() >= MAX_DEVICES || devices.iter().any(|d| d.id == device.id) {
                return;
            }
            let color = config::free_color(devices);
            devices.push(DeviceConfig {
                id: device.id,
                name: device.name,
                label: String::new(),
                kind: device.kind,
                color,
                mics: Vec::new(),
            });
        });
    }

    pub fn remove_device(&self, id: &str) {
        self.update(|config| config.devices.retain(|d| d.id != id));
    }

    pub fn set_label(&self, id: &str, label: &str) {
        self.update_device(id, |device| device.label = label.trim().into());
    }

    /// `mic` で喋っている間の `id` の音量を調べられるようにする。
    pub fn link_mic(&self, id: &str, mic: DeviceInfo) {
        // 同じマイクをほかの監視対象にも紐づけていれば、名前を引き継ぐ。
        let devices = self.config().0.devices;
        let mut known = devices.iter().flat_map(|d| &d.mics);
        let label = known
            .find(|m| m.id == mic.id)
            .map_or(String::new(), |m| m.label.clone());
        self.update_device(id, |device| {
            let mics = &mut device.mics;
            if mics.len() >= MAX_MICS || mic.id == id || mics.iter().any(|m| m.id == mic.id) {
                return;
            }
            mics.push(MicConfig {
                id: mic.id,
                name: mic.name,
                label,
                kind: mic.kind,
            });
        });
    }

    pub fn unlink_mic(&self, id: &str, mic_id: &str) {
        self.update_device(id, |device| device.mics.retain(|m| m.id != mic_id));
    }

    pub fn set_mic_label(&self, id: &str, mic_id: &str, label: &str) {
        self.update_device(id, |device| {
            if let Some(mic) = device.mics.iter_mut().find(|m| m.id == mic_id) {
                mic.label = label.trim().into();
            }
        });
    }

    fn update_device(&self, id: &str, change: impl FnOnce(&mut DeviceConfig)) {
        self.update(|config| {
            if let Some(device) = config.devices.iter_mut().find(|d| d.id == id) {
                change(device);
            }
        });
    }

    pub fn tracks(&self) -> Vec<Track> {
        let inner = self.inner.lock().unwrap();
        let shared = |id: &String| inner.monitors[id].shared.clone();
        let mic = |config: &MicConfig| Mic {
            shared: shared(&config.id),
            config: config.clone(),
        };
        inner
            .config
            .devices
            .iter()
            .map(|device| Track {
                shared: shared(&device.id),
                mics: device.mics.iter().map(mic).collect(),
                device: device.clone(),
            })
            .collect()
    }

    pub fn live(&self) -> Vec<Live> {
        self.tracks()
            .into_iter()
            .map(|track| {
                let (momentary, short_term) = track.current();
                Live {
                    status: track.shared.status(),
                    id: track.device.id,
                    momentary,
                    short_term,
                    mics: track
                        .mics
                        .into_iter()
                        .map(|mic| LiveMic {
                            status: mic.shared.status(),
                            speaking: mic.is_speaking(),
                            id: mic.config.id,
                        })
                        .collect(),
                }
            })
            .collect()
    }

    pub fn chart(&self) -> Chart {
        let config = self.config().0;
        let range = config.range_seconds as i64 * 1000 / HOP_MS;
        let end = now_hop();
        let step = (range + CHART_POINTS - 1) / CHART_POINTS;
        // 絶対時刻に揃えておくと、時間が進んでも同じ区間が同じ値のまま左へ流れる。
        let start = (end - range).div_euclid(step) * step;
        Chart {
            start_ms: start * HOP_MS,
            step_ms: step * HOP_MS,
            end_ms: end * HOP_MS,
            tracks: self
                .tracks()
                .into_iter()
                .map(|track| {
                    let history = track.shared.history.lock().unwrap();
                    let values = series(&history, config.metric, start, end, step);
                    let points = history.range(end - range, end);
                    drop(history);
                    ChartTrack {
                        id: track.device.id,
                        values: values.into_iter().map(|v| v.map(|v| round(v, 2))).collect(),
                        stats: stats(&points),
                    }
                })
                .collect(),
        }
    }
}

impl Inner {
    /// 設定にあるデバイスとマイクだけを計測している状態にする。
    fn sync_monitors(&mut self) {
        let needed: HashSet<&String> = self.config.captured_ids().collect();
        for (id, monitor) in self.monitors.extract_if(|id, _| !needed.contains(id)) {
            let history = std::mem::take(&mut *monitor.shared.history.lock().unwrap());
            park(&mut self.parked, &id, history, now_hop());
        }
        for id in needed {
            if !self.monitors.contains_key(id) {
                let history = self.parked.remove(id).unwrap_or_default();
                self.monitors
                    .insert(id.clone(), Monitor::start(id.clone(), history));
            }
        }
    }
}

/// 監視を外したデバイスの履歴をしまう。貯まり続けないように、期限と台数で上限を設ける。
fn park(parked: &mut HashMap<String, History>, id: &str, history: History, now: i64) {
    parked.insert(id.to_owned(), history);
    parked.retain(|_, history| !history.is_empty() && now - history.end() < RETENTION_HOPS as i64);
    while parked.len() > MAX_PARKED {
        let oldest = parked
            .iter()
            .min_by_key(|(_, history)| history.end())
            .map(|(id, _)| id.clone())
            .expect("空ではない");
        parked.remove(&oldest);
    }
}

fn describe_error(path: &Path, result: io::Result<()>) -> Option<String> {
    result
        .err()
        .map(|error| format!("{}: {error}", path.display()))
}

impl Track {
    /// 現在の Momentary と Short-term。計測が止まっていれば `None`。
    pub fn current(&self) -> (Option<f64>, Option<f64>) {
        let history = self.shared.history.lock().unwrap();
        if now_hop() - history.end() > 20 {
            return (None, None);
        }
        (
            history.current(MOMENTARY_HOPS),
            history.current(SHORT_TERM_HOPS),
        )
    }
}

impl Mic {
    /// いま喋っているか。画面で確かめやすいように、ひと呼吸の間は喋っているものとして扱う。
    fn is_speaking(&self) -> bool {
        const HOLD_HOPS: i64 = 5;
        let history = self.shared.history.lock().unwrap();
        history
            .range(now_hop() - HOLD_HOPS, history.end())
            .iter()
            .any(balance::is_speaking)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::DeviceKind, history::Point};

    fn history(last: i64) -> History {
        let mut history = History::default();
        history.push(last, Point::new(-20.0, -10.0, 0.0));
        history
    }

    #[test]
    fn histories_of_removed_devices_do_not_pile_up() {
        let mut parked = HashMap::new();
        for i in 0..100 {
            park(&mut parked, &format!("device {i}"), history(1000 + i), 1200);
        }
        assert_eq!(parked.len(), MAX_PARKED);
        assert!(parked.contains_key("device 99") && !parked.contains_key("device 50"));

        let a_day_later = 1200 + RETENTION_HOPS as i64;
        park(&mut parked, "new", history(a_day_later), a_day_later);
        assert_eq!(parked.keys().collect::<Vec<_>>(), ["new"]);
    }

    #[test]
    fn a_shared_microphone_is_measured_until_nothing_needs_it() {
        let dir = std::env::temp_dir().join(format!("onpachan-mics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = Engine::new(dir.join("config.json"));
        let device = |id: &str| DeviceInfo {
            id: id.into(),
            name: id.into(),
            kind: DeviceKind::Input,
        };
        let measured = || {
            let inner = engine.inner.lock().unwrap();
            let mut ids: Vec<_> = inner.monitors.keys().cloned().collect();
            ids.sort();
            ids
        };
        engine.add_device(device("a"));
        engine.add_device(device("b"));
        engine.link_mic("a", device("a"));
        engine.link_mic("a", device("mic"));
        engine.link_mic("a", device("mic"));
        engine.set_mic_label("a", "mic", " 走者 ");
        engine.link_mic("b", device("mic"));
        let labels: Vec<_> = engine
            .tracks()
            .iter()
            .flat_map(|t| &t.mics)
            .map(|m| m.config.display_name().to_owned())
            .collect();
        assert_eq!(labels, ["走者", "走者"]);
        assert_eq!(measured(), ["a", "b", "mic"]);

        engine.unlink_mic("a", "mic");
        assert_eq!(measured(), ["a", "b", "mic"]);
        engine.add_device(device("mic"));
        engine.remove_device("b");
        assert_eq!(measured(), ["a", "mic"]);
        engine.remove_device("mic");
        assert_eq!(measured(), ["a"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
