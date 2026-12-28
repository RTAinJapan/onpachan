//! 監視対象のデバイス・履歴・設定をまとめて持つ、UI と MCP の共通の窓口。

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

use crate::{
    audio::{DeviceInfo, Monitor, Shared, Status, now_hop},
    balance::round,
    config::{self, Config, DeviceConfig, Language, Layout, MAX_DEVICES, Role},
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
    monitors: HashMap<String, Monitor>,
    /// 監視を外したデバイスの履歴。誤って外しても、戻せば続きから見られるように残す。
    parked: HashMap<String, History>,
}

/// 監視中のデバイス 1 つ分の参照。
pub struct Track {
    pub device: DeviceConfig,
    pub shared: Arc<Shared>,
}

#[derive(Serialize)]
pub struct Live {
    id: String,
    status: Status,
    momentary: Option<f64>,
    short_term: Option<f64>,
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
        let monitors = config
            .devices
            .iter()
            .map(|d| {
                (
                    d.id.clone(),
                    Monitor::start(d.id.clone(), History::default()),
                )
            })
            .collect();
        Engine {
            path,
            inner: Mutex::new(Inner {
                config,
                save_error,
                monitors,
                parked: HashMap::new(),
            }),
        }
    }

    /// 現在の設定と、保存に失敗していればその理由。
    pub fn config(&self) -> (Config, Option<String>) {
        let inner = self.inner.lock().unwrap();
        (inner.config.clone(), inner.save_error.clone())
    }

    /// 設定を変更して保存する。
    pub fn update<T>(&self, change: impl FnOnce(&mut Config) -> T) -> T {
        self.update_inner(|inner| change(&mut inner.config))
    }

    fn update_inner<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.config.clone();
        let result = change(&mut inner);
        if inner.config != before {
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
        self.update_inner(|inner| {
            let devices = &mut inner.config.devices;
            if devices.len() >= MAX_DEVICES || devices.iter().any(|d| d.id == device.id) {
                return;
            }
            let color = config::free_color(devices);
            let history = inner.parked.remove(&device.id).unwrap_or_default();
            inner.monitors.insert(
                device.id.clone(),
                Monitor::start(device.id.clone(), history),
            );
            devices.push(DeviceConfig {
                id: device.id,
                name: device.name,
                label: String::new(),
                kind: device.kind,
                role: Role::default(),
                color,
            });
        });
    }

    pub fn remove_device(&self, id: &str) {
        self.update_inner(|inner| {
            inner.config.devices.retain(|d| d.id != id);
            if let Some(monitor) = inner.monitors.remove(id) {
                let history = std::mem::take(&mut *monitor.shared.history.lock().unwrap());
                park(&mut inner.parked, id, history, now_hop());
            }
        });
    }

    pub fn set_role(&self, id: &str, role: Role) {
        self.update(|config| {
            if let Some(device) = config.devices.iter_mut().find(|d| d.id == id) {
                device.role = role;
            }
        });
    }

    pub fn set_label(&self, id: &str, label: &str) {
        self.update(|config| {
            if let Some(device) = config.devices.iter_mut().find(|d| d.id == id) {
                device.label = label.trim().into();
            }
        });
    }

    pub fn tracks(&self) -> Vec<Track> {
        let inner = self.inner.lock().unwrap();
        inner
            .config
            .devices
            .iter()
            .map(|device| Track {
                device: device.clone(),
                shared: inner.monitors[&device.id].shared.clone(),
            })
            .collect()
    }

    pub fn live(&self) -> Vec<Live> {
        self.tracks()
            .into_iter()
            .map(|track| {
                let (momentary, short_term) = track.current();
                Live {
                    status: track.status(),
                    id: track.device.id,
                    momentary,
                    short_term,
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

/// 監視を外したデバイスの履歴をしまう。履歴は 1 台で最大 28MB になるので、期限と台数で上限を設ける。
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
    pub fn status(&self) -> Status {
        self.shared.status.lock().unwrap().clone()
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{BANDS, Point};

    fn history(last: i64) -> History {
        let mut history = History::default();
        history.push(last, Point::new(-20.0, -10.0, 0.0, [-40.0; BANDS]));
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
}
