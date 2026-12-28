//! デバイスの列挙と、1 デバイスを監視し続けるスレッド。

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::{
    history::{HOP_MS, History},
    meter::Meter,
};

#[cfg(windows)]
#[path = "audio/wasapi.rs"]
mod backend;
#[cfg(not(windows))]
#[path = "audio/pulse.rs"]
mod backend;

pub use backend::list_devices;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    /// Playback device; what is being played on it is captured by loopback.
    Output,
    /// Recording device.
    Input,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
}

#[derive(Clone, PartialEq, Debug, Serialize, schemars::JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Connecting,
    Running,
    /// The device is missing or could not be opened. Reconnection is attempted automatically.
    Unavailable {
        reason: String,
    },
}

pub fn now_hop() -> i64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("システム時刻が 1970 年より前になっている");
    now.as_millis() as i64 / HOP_MS
}

pub struct Shared {
    pub history: Mutex<History>,
    pub status: Mutex<Status>,
}

impl Shared {
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

/// 監視中のデバイス。破棄すると監視も止まる。
pub struct Monitor {
    pub shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
}

impl Monitor {
    pub fn start(id: String, history: History) -> Self {
        let shared = Arc::new(Shared {
            history: Mutex::new(history),
            status: Mutex::new(Status::Connecting),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (worker_shared, worker_stop) = (shared.clone(), stop.clone());
        thread::spawn(move || {
            while !worker_stop.load(Ordering::Relaxed) {
                if let Err(error) = capture(&id, &worker_shared, &worker_stop) {
                    *worker_shared.status.lock().unwrap() = Status::Unavailable {
                        reason: format!("{error:#}"),
                    };
                    for _ in 0..20 {
                        if !worker_stop.load(Ordering::Relaxed) {
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            }
        });
        Monitor { shared, stop }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// 無音の間はデータが届かないデバイスで、これだけ途絶えたら無音とみなす。
const SILENCE_AFTER: Duration = Duration::from_millis(300);

/// 停止を指示されるまで計測を続ける。デバイスが使えなくなったらエラーで戻る。
fn capture(id: &str, shared: &Shared, stop: &AtomicBool) -> anyhow::Result<()> {
    let mut source = backend::Source::open(id)?;
    let mut meter = Meter::new(source.channels, source.rate)
        .with_context(|| format!("{}ch {}Hz", source.channels, source.rate))?;
    let mut timeline = Timeline::new(now_hop());
    let mut samples = Vec::new();
    let mut last_audio = Instant::now();
    *shared.status.lock().unwrap() = Status::Running;

    while !stop.load(Ordering::Relaxed) {
        samples.clear();
        source.read(&mut samples)?;
        if !samples.is_empty() {
            last_audio = Instant::now();
        }
        let points = meter.push(&samples)?;
        timeline.audio(&mut shared.history.lock().unwrap(), points, now_hop());
        if backend::SILENCE_IS_OMITTED && last_audio.elapsed() > SILENCE_AFTER {
            timeline.silence(&mut shared.history.lock().unwrap(), &mut meter, now_hop())?;
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

/// 計測結果を壁時計に合わせて記録する。
///
/// デバイスごとにクロックが違い、音が途切れることもあるので、サンプル数だけで時刻を決めると
/// 長時間でデバイス間の時間軸がずれていく。
struct Timeline {
    next: i64,
}

/// これ以上遅れたら、スリープ復帰などで時間が飛んだとみなす。
const MAX_CATCH_UP_HOPS: i64 = 50;
/// 配信の遅延やジッターとして許す遅れ。
const ALLOWED_LAG_HOPS: i64 = 5;

impl Timeline {
    fn new(now: i64) -> Self {
        Timeline { next: now }
    }

    fn audio(&mut self, history: &mut History, points: Vec<crate::history::Point>, now: i64) {
        // PC の時計が大きく戻された。未来の時刻の記録を残すと、そこに追いつくまで何も記録できない。
        if self.next.max(history.end()) - now > MAX_CATCH_UP_HOPS {
            history.truncate(now);
            self.next = now;
        }
        let Some(last) = points.last().copied() else {
            return;
        };
        for point in points {
            if self.next <= now {
                history.push(self.next, point);
                self.next += 1;
            }
        }
        let lag = now - self.next;
        if lag > MAX_CATCH_UP_HOPS {
            self.next = now; // 計測なしの区間として残す。
        } else if lag > ALLOWED_LAG_HOPS {
            while self.next < now {
                history.push(self.next, last);
                self.next += 1;
            }
        }
    }

    fn silence(
        &mut self,
        history: &mut History,
        meter: &mut Meter,
        now: i64,
    ) -> anyhow::Result<()> {
        if now - self.next > MAX_CATCH_UP_HOPS {
            self.next = now;
        }
        while self.next < now - 1 {
            history.push(self.next, meter.push_silence()?);
            self.next += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{FLOOR_DB, Point};

    fn points(lufs: f64, count: usize) -> Vec<Point> {
        vec![Point::new(lufs, lufs, 0.0); count]
    }

    fn loudness(history: &History, from: i64, to: i64) -> Vec<Option<f64>> {
        history
            .range(from, to)
            .iter()
            .map(|p| p.map(|p| p.loudness()))
            .collect()
    }

    #[test]
    fn slow_device_clock_is_padded_and_fast_clock_is_dropped() {
        let (mut history, mut timeline) = (History::default(), Timeline::new(100));
        for now in 100..200 {
            // 10 回に 1 回届かない = 10% 遅い時計
            timeline.audio(&mut history, points(-20.0, (now % 10 != 0) as usize), now);
        }
        assert!(200 - history.end() <= ALLOWED_LAG_HOPS + 1);
        assert!(
            loudness(&history, 101, history.end())
                .iter()
                .all(|l| *l == Some(-20.0))
        );
        for now in 200..300 {
            timeline.audio(&mut history, points(-20.0, 2), now);
            assert!(history.end() <= now + 1);
        }
    }

    #[test]
    fn stopped_playback_becomes_silence_and_long_jumps_become_gaps() {
        let (mut history, mut timeline) = (History::default(), Timeline::new(100));
        let mut meter = Meter::new(2, 48_000).unwrap();
        timeline.audio(&mut history, points(-20.0, 1), 100);
        timeline.silence(&mut history, &mut meter, 110).unwrap();
        assert_eq!(loudness(&history, 100, 109)[1..], [Some(FLOOR_DB); 8]);

        timeline.silence(&mut history, &mut meter, 10_000).unwrap();
        timeline.audio(&mut history, points(-20.0, 1), 10_001);
        assert_eq!(loudness(&history, 109, 10_000), vec![None; 9_891]);
        assert_eq!(loudness(&history, 10_000, 10_001), [Some(-20.0)]);
    }

    #[test]
    fn recording_continues_after_the_pc_clock_is_set_back() {
        let (mut history, mut timeline) = (History::default(), Timeline::new(10_000));
        for now in 10_000..10_100 {
            timeline.audio(&mut history, points(-20.0, 1), now);
        }
        // 時計が戻った直後の周回では、まだ音声が届いていないこともある。
        timeline.audio(&mut history, Vec::new(), 10_020);
        for now in 10_020..10_030 {
            timeline.audio(&mut history, points(-30.0, 1), now);
        }
        assert_eq!(history.end(), 10_030);
        assert_eq!(
            loudness(&history, 10_018, 10_022),
            [Some(-20.0), Some(-20.0), Some(-30.0), Some(-30.0)]
        );

        // 履歴全体より前まで戻った場合と、その後で接続し直した場合。
        let mut timeline = Timeline::new(500);
        timeline.audio(&mut history, points(-40.0, 1), 500);
        assert_eq!((history.first(), history.end()), (500, 501));
    }
}
