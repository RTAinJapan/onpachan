//! 100ms 刻みの計測履歴と、そこから求めるラウドネス統計。
//!
//! 保存するのは 100ms ごとの K 特性ラウドネスだけで、Momentary (400ms) / Short-term (3s) /
//! Integrated / LRA はすべて読み出し時に計算する。BS.1770 のゲーティングブロックは
//! 「400ms 窓・100ms ステップ」なので、任意の期間について規格どおりの値が得られる。

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// 時間軸の最小単位。Unix 時刻をこの単位で割ったものを全デバイス共通のインデックスにする。
pub const HOP_MS: i64 = 100;
pub const RETENTION_HOPS: usize = 24 * 60 * 60 * 10;

/// 1/3 オクターブバンド数 (50Hz〜16kHz)。
pub const BANDS: usize = 26;

pub const MOMENTARY_HOPS: usize = 4;
pub const SHORT_TERM_HOPS: usize = 30;

/// 無音の下限値。-inf の代わりに使う。
pub const FLOOR_DB: f64 = -120.0;

const ABSOLUTE_GATE: f64 = -70.0;

pub fn db_to_power(db: f64) -> f64 {
    10f64.powf(db / 10.0)
}

pub fn power_to_db(power: f64) -> f64 {
    if power > 0.0 {
        (10.0 * power.log10()).max(FLOOR_DB)
    } else {
        FLOOR_DB
    }
}

/// 100ms 分の計測値。24 時間で 1 デバイスあたり約 28MB に収まるよう量子化している。
#[derive(Clone, Copy)]
pub struct Point {
    /// 0.01 LUFS 単位。`i16::MIN` は計測していない区間。
    loudness: i16,
    /// 0.01 dBTP 単位。
    peak: i16,
    /// 音声らしさ 0〜255。
    voice: u8,
    /// 0.5dB 単位。0 が FLOOR_DB。
    bands: [u8; BANDS],
}

impl Point {
    const GAP: Point = Point {
        loudness: i16::MIN,
        peak: i16::MIN,
        voice: 0,
        bands: [0; BANDS],
    };

    pub fn new(loudness: f64, peak: f64, voice: f32, bands: [f64; BANDS]) -> Self {
        let centi = |db: f64| (db.clamp(FLOOR_DB, 100.0) * 100.0).round() as i16;
        Point {
            loudness: centi(loudness),
            peak: centi(peak),
            voice: (voice * 255.0).round() as u8,
            bands: bands.map(|db| ((db - FLOOR_DB) * 2.0).round().clamp(0.0, 255.0) as u8),
        }
    }

    pub fn loudness(&self) -> f64 {
        self.loudness as f64 / 100.0
    }

    pub fn peak(&self) -> f64 {
        self.peak as f64 / 100.0
    }

    pub fn voice(&self) -> f32 {
        self.voice as f32 / 255.0
    }

    /// 各バンドのパワー (フルスケール基準の線形値)。
    pub fn band_powers(&self) -> [f64; BANDS] {
        self.bands.map(|q| {
            if q == 0 {
                0.0
            } else {
                db_to_power(FLOOR_DB + q as f64 / 2.0)
            }
        })
    }

    fn is_gap(&self) -> bool {
        self.loudness == i16::MIN
    }
}

#[derive(Default)]
pub struct History {
    first: i64,
    points: VecDeque<Point>,
}

impl History {
    /// 最後に記録した hop の次。
    pub fn end(&self) -> i64 {
        self.first + self.points.len() as i64
    }

    pub fn first(&self) -> i64 {
        self.first
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// `hop` に記録する。間が空いていれば計測なしとして埋め、過去の hop は無視する。
    pub fn push(&mut self, hop: i64, point: Point) {
        if self.points.is_empty() || hop - self.end() >= RETENTION_HOPS as i64 {
            self.points.clear();
            self.first = hop;
        }
        if hop < self.end() {
            return;
        }
        while self.end() < hop {
            self.points.push_back(Point::GAP);
        }
        self.points.push_back(point);
        while self.points.len() > RETENTION_HOPS {
            self.points.pop_front();
            self.first += 1;
        }
    }

    /// `hop` 以降の記録を捨てる。
    pub fn truncate(&mut self, hop: i64) {
        self.points
            .truncate(usize::try_from(hop - self.first).unwrap_or(0));
    }

    /// `from..to` を切り出す。計測していない hop は `None`。
    pub fn range(&self, from: i64, to: i64) -> Vec<Option<Point>> {
        (from..to)
            .map(|hop| {
                let index = usize::try_from(hop - self.first).ok()?;
                self.points.get(index).filter(|p| !p.is_gap()).copied()
            })
            .collect()
    }

    /// 直近 `window` hop の平均ラウドネス。
    pub fn current(&self, window: usize) -> Option<f64> {
        let range = self.range(self.end() - window as i64, self.end());
        windowed_power(&range, window)
            .last()
            .copied()
            .flatten()
            .map(power_to_db)
    }
}

/// 各 hop で終わる `window` hop 分の平均パワー。窓が計測なしの区間にかかる場合は `None`。
fn windowed_power(points: &[Option<Point>], window: usize) -> Vec<Option<f64>> {
    let powers: Vec<Option<f64>> = points
        .iter()
        .map(|p| p.map(|p| db_to_power(p.loudness())))
        .collect();
    let mut run = 0;
    powers
        .iter()
        .enumerate()
        .map(|(i, power)| {
            run = if power.is_some() { run + 1 } else { 0 };
            (run >= window)
                .then(|| powers[i + 1 - window..=i].iter().flatten().sum::<f64>() / window as f64)
        })
        .collect()
}

#[derive(
    Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    /// 400ms window.
    Momentary,
    /// 3s window.
    #[default]
    ShortTerm,
}

impl Metric {
    pub fn hops(self) -> usize {
        match self {
            Metric::Momentary => MOMENTARY_HOPS,
            Metric::ShortTerm => SHORT_TERM_HOPS,
        }
    }
}

/// `from..to` を `step` hop ごとに平均した系列。`from` は `step` の倍数であること。
pub fn series(
    history: &History,
    metric: Metric,
    from: i64,
    to: i64,
    step: i64,
) -> Vec<Option<f64>> {
    let lead = metric.hops() as i64 - 1;
    let points = history.range(from - lead, to);
    let powers = windowed_power(&points, metric.hops());
    powers[lead as usize..]
        .chunks(step as usize)
        .map(mean_db)
        .collect()
}

fn mean_db(powers: &[Option<f64>]) -> Option<f64> {
    let count = powers.iter().flatten().count();
    (count > 0).then(|| power_to_db(powers.iter().flatten().sum::<f64>() / count as f64))
}

#[derive(Clone, Debug, Default, Serialize, schemars::JsonSchema)]
pub struct Stats {
    /// Gated integrated loudness over the range (ITU-R BS.1770-4), LUFS. Null if everything is below the -70 LUFS gate.
    pub integrated_lufs: Option<f64>,
    /// Loudness range (EBU Tech 3342), LU.
    pub loudness_range_lu: Option<f64>,
    /// Highest momentary (400ms) loudness, LUFS.
    pub max_momentary_lufs: Option<f64>,
    /// Highest short-term (3s) loudness, LUFS.
    pub max_short_term_lufs: Option<f64>,
    /// Highest true peak, dBTP.
    pub max_true_peak_dbtp: Option<f64>,
}

pub fn stats(points: &[Option<Point>]) -> Stats {
    let momentary = windowed_power(points, MOMENTARY_HOPS);
    let short_term = windowed_power(points, SHORT_TERM_HOPS);
    let max = |powers: &[Option<f64>]| {
        powers
            .iter()
            .flatten()
            .copied()
            .reduce(f64::max)
            .map(power_to_db)
    };
    Stats {
        integrated_lufs: gated(&momentary, -10.0).map(|blocks| power_to_db(mean(&blocks))),
        loudness_range_lu: loudness_range(&short_term),
        max_momentary_lufs: max(&momentary),
        max_short_term_lufs: max(&short_term),
        max_true_peak_dbtp: points.iter().flatten().map(Point::peak).reduce(f64::max),
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// 絶対ゲートと、その平均からの相対ゲートを通過したブロック。
fn gated(powers: &[Option<f64>], relative_db: f64) -> Option<Vec<f64>> {
    let absolute = db_to_power(ABSOLUTE_GATE);
    let mut blocks: Vec<f64> = powers
        .iter()
        .flatten()
        .copied()
        .filter(|p| *p >= absolute)
        .collect();
    if blocks.is_empty() {
        return None;
    }
    let relative = mean(&blocks) * db_to_power(relative_db);
    blocks.retain(|p| *p >= relative);
    Some(blocks)
}

fn loudness_range(short_term: &[Option<f64>]) -> Option<f64> {
    let mut blocks = gated(short_term, -20.0)?;
    Some(
        percentile(&mut blocks, 0.95).log10() * 10.0 - percentile(&mut blocks, 0.10).log10() * 10.0,
    )
}

/// `values` は並べ替えられる。空であってはならない。
pub fn percentile(values: &mut [f64], q: f64) -> f64 {
    let index = ((values.len() - 1) as f64 * q).round() as usize;
    *values.select_nth_unstable_by(index, f64::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(lufs: f64) -> Point {
        Point::new(lufs, lufs, 0.0, [FLOOR_DB; BANDS])
    }

    #[test]
    fn gaps_break_windows_and_past_hops_are_ignored() {
        let mut history = History::default();
        for hop in (1000..1010).chain(1012..1020) {
            history.push(hop, point(-20.0));
        }
        history.push(1015, point(0.0));
        assert_eq!((history.first(), history.end()), (1000, 1020));

        let m = series(&history, Metric::Momentary, 1000, 1020, 1);
        assert!(m[..3].iter().all(Option::is_none));
        assert!((m[3].unwrap() + 20.0).abs() < 1e-6);
        assert!(
            m[10..15].iter().all(Option::is_none),
            "欠測をまたぐ窓は値を持たない"
        );
        assert!((m[15].unwrap() + 20.0).abs() < 1e-6);
        assert_eq!(history.current(SHORT_TERM_HOPS), None);
    }

    #[test]
    fn retention_drops_oldest_points() {
        let mut history = History::default();
        for hop in 0..RETENTION_HOPS as i64 + 5 {
            history.push(hop, point(-20.0));
        }
        assert_eq!(history.first(), 5);
        history.push(10 * RETENTION_HOPS as i64, point(-20.0));
        assert_eq!(history.first(), 10 * RETENTION_HOPS as i64);
    }

    #[test]
    fn integrated_loudness_ignores_silence_and_quiet_parts() {
        let points: Vec<_> = [(-20.0, 600), (-120.0, 600), (-45.0, 600)]
            .iter()
            .flat_map(|&(lufs, n)| std::iter::repeat_n(Some(point(lufs)), n))
            .collect();
        let stats = stats(&points);
        assert!(
            (stats.integrated_lufs.unwrap() + 20.0).abs() < 0.1,
            "{stats:?}"
        );
        assert_eq!(stats.max_true_peak_dbtp, Some(-20.0));
    }

    /// EBU Tech 3342 のテスト信号 1 相当: -20 LUFS と -30 LUFS が 20 秒ずつ → LRA 10 LU。
    #[test]
    fn loudness_range_matches_ebu_test_signal() {
        let points: Vec<_> = [-20.0, -30.0]
            .iter()
            .flat_map(|&lufs| std::iter::repeat_n(Some(point(lufs)), 200))
            .collect();
        assert!((stats(&points).loudness_range_lu.unwrap() - 10.0).abs() < 1.0);
    }

    #[test]
    fn empty_range_has_no_stats() {
        assert!(stats(&[None; 50]).integrated_lufs.is_none());
        assert!(stats(&[]).loudness_range_lu.is_none());
    }
}
