//! 声と背景音 (ゲーム・BGM) のどちらがどちらに埋もれているかを推定する。
//!
//! LUFS の差だけでは「低音だけ大きいゲーム音」と「声と同じ帯域のBGM」を区別できないため、
//! 声の聴き取りやすさは ANSI S3.5-1997 (Speech Intelligibility Index) の 1/3 オクターブ法に
//! 沿って、帯域ごとの SN 比から求める。変動する雑音に対応するため、発話単位の平均スペクトルと
//! 100ms ごとの背景音スペクトルを比べて平均する (Extended SII の考え方)。
//!
//! どちらも「背景音に g dB のゲインを掛けたら」という仮定で評価し直せるよう、SN 比の
//! ヒストグラムとして集計しておく。

use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    history::{BANDS, Point, db_to_power, percentile, power_to_db},
    meter::band_center,
};

/// ANSI S3.5-1997 Table 3 の帯域重要度 (160Hz〜8kHz)。
const IMPORTANCE: [f64; 18] = [
    0.0083, 0.0095, 0.0150, 0.0289, 0.0440, 0.0578, 0.0653, 0.0711, 0.0818, 0.0844, 0.0882, 0.0898,
    0.0868, 0.0844, 0.0771, 0.0527, 0.0364, 0.0185,
];
const FIRST_SPEECH_BAND: usize = 5;

/// 規格が「悪い」「良い」とする SII の境界。
const CLARITY_POOR: f64 = 0.45;
const CLARITY_GOOD: f64 = 0.75;

/// 声より前に出ている時間・帯域がこれより少ない背景音は「埋もれている」とみなす。
const BACKGROUND_HEARD: f64 = 0.10;
/// 同じ帯域でマスカーよりこれだけ小さくても、背景音はまだ気付ける。
const DETECTION_MARGIN_DB: f64 = 5.0;
/// 言葉の切れ目でも、直前までの声の余韻 (継時マスキング) で隠れる分。その発話の平均スペクトルからの相対値。
const FORWARD_MASKING_DB: f64 = -20.0;
/// 声を普通の音量で聴いているときの、部屋の雑音などで聴こえなくなる帯域ごとの下限。声の大きさからの相対値。
const AMBIENT_FLOOR_DB: f64 = -30.0;
/// 背景音のうち、最も強い帯域からこれ以上小さい帯域は評価に含めない。
const RELEVANT_BAND_RANGE_DB: f64 = 30.0;
/// これより小さい音は鳴っていないものとして扱う (LUFS)。
const ACTIVE_LUFS: f64 = -60.0;

const VOICE_THRESHOLD: f32 = 0.5;
const MAX_PAUSE_HOPS: usize = 5;
const MIN_SPEECH_HOPS: usize = 3;
const MAX_SEGMENT_HOPS: usize = 100;

pub const SCENARIO_GAINS: [f64; 9] = [-12.0, -9.0, -6.0, -3.0, 0.0, 3.0, 6.0, 9.0, 12.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Speech is likely hard to understand because the background covers it.
    VoiceBuried,
    /// Speech is understandable but competes with the background.
    VoiceMarginal,
    /// Both can be heard.
    Balanced,
    /// The background is playing but is mostly covered by the voice.
    BackgroundBuried,
    /// The background is effectively silent.
    BackgroundSilent,
}

/// 帯域 `from` のマスカーが帯域 `to` に及ぼすパワーの倍率。高域側へのみ広がる。
///
/// 規格の広がりの傾きは再生音量 (dB SPL) に依存するが、実際の再生音量は知りようがないので、
/// やや大きめの音量に相当する -40dB/oct に固定する。
struct Spreading([[f64; BANDS]; BANDS]);

impl Spreading {
    fn new() -> Self {
        const SLOPE_DB_PER_OCTAVE: f64 = -40.0;
        Spreading(std::array::from_fn(|to| {
            std::array::from_fn(|from| {
                let ratio = band_center(to) / band_center(from);
                match from.cmp(&to) {
                    std::cmp::Ordering::Less => {
                        ratio * db_to_power(SLOPE_DB_PER_OCTAVE * (0.89 * ratio).log2())
                    }
                    std::cmp::Ordering::Equal => 1.0,
                    std::cmp::Ordering::Greater => 0.0,
                }
            })
        }))
    }

    fn apply(&self, powers: &[f64; BANDS]) -> [f64; BANDS] {
        std::array::from_fn(|to| (0..=to).map(|from| self.0[to][from] * powers[from]).sum())
    }
}

/// 重み付きの SN 比分布。背景音のゲインを変えたときの指標を再計算なしで求めるために使う。
struct SnrHistogram(Vec<f64>);

impl SnrHistogram {
    const MIN_DB: f64 = -80.0;
    const STEP_DB: f64 = 0.25;
    const BINS: usize = 640;

    fn new() -> Self {
        SnrHistogram(vec![0.0; Self::BINS])
    }

    /// 加えた SN 比 (dB) を返す。
    fn add(&mut self, signal: f64, masker: f64, weight: f64) -> f64 {
        let snr = 10.0 * ((signal + 1e-15) / (masker + 1e-15)).log10();
        let bin = ((snr - Self::MIN_DB) / Self::STEP_DB).clamp(0.0, Self::BINS as f64 - 1.0);
        self.0[bin as usize] += weight;
        snr
    }

    fn mean(&self, score: impl Fn(f64) -> f64) -> f64 {
        let (mut sum, mut total) = (0.0, 0.0);
        for (bin, weight) in self.0.iter().enumerate().filter(|(_, w)| **w > 0.0) {
            sum += weight * score(Self::MIN_DB + (bin as f64 + 0.5) * Self::STEP_DB);
            total += weight;
        }
        if total > 0.0 { sum / total } else { 0.0 }
    }
}

fn band_audibility(snr: f64) -> f64 {
    ((snr + 15.0) / 30.0).clamp(0.0, 1.0)
}

/// ひと続きの発話 (最長 10 秒)。
struct Segment {
    from: usize,
    to: usize,
    voice_power: f64,
    background_power: f64,
    /// 声 / 背景音。帯域重要度で重み付け。
    voice_snr: SnrHistogram,
    /// 低・中・高域だけで見た明瞭度。
    region_clarity: [f64; 3],
    /// 背景音 / 声。
    background_snr: SnrHistogram,
}

const REGIONS: [&str; 3] = ["low (160-500 Hz)", "mid (630-2000 Hz)", "high (2.5-8 kHz)"];

fn region(speech_band: usize) -> usize {
    match speech_band {
        0..=5 => 0,
        6..=11 => 1,
        _ => 2,
    }
}

impl Segment {
    fn clarity(&self, background_gain: f64) -> f64 {
        self.voice_snr
            .mean(|snr| band_audibility(snr - background_gain))
    }

    fn background_audibility(&self, background_gain: f64) -> f64 {
        self.background_snr.mean(|snr| {
            if snr + background_gain >= -DETECTION_MARGIN_DB {
                1.0
            } else {
                0.0
            }
        })
    }

    /// 判定と、その根拠になった明瞭度。
    fn judge(&self, background_gain: f64) -> (Verdict, f64) {
        let clarity = self.clarity(background_gain);
        let verdict = if power_to_db(self.background_power) + background_gain < ACTIVE_LUFS {
            Verdict::BackgroundSilent
        } else if clarity < CLARITY_POOR {
            Verdict::VoiceBuried
        } else if self.background_audibility(background_gain) < BACKGROUND_HEARD {
            Verdict::BackgroundBuried
        } else if clarity < CLARITY_GOOD {
            Verdict::VoiceMarginal
        } else {
            Verdict::Balanced
        };
        (verdict, clarity)
    }

    fn hops(&self) -> f64 {
        (self.to - self.from) as f64
    }
}

/// 発話区間を hop 番号の範囲で返す。
fn speech_segments(voice: &[Option<Point>]) -> Vec<(usize, usize)> {
    let speaking = |p: &Option<Point>| {
        p.is_some_and(|p| p.voice() >= VOICE_THRESHOLD && p.loudness() > ACTIVE_LUFS)
    };
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, _) in voice.iter().enumerate().filter(|(_, p)| speaking(p)) {
        match runs.last_mut() {
            Some((_, end)) if i - *end <= MAX_PAUSE_HOPS => *end = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    runs.into_iter()
        .filter(|(from, to)| to - from >= MIN_SPEECH_HOPS)
        .flat_map(|(from, to)| {
            let parts = (to - from).div_ceil(MAX_SEGMENT_HOPS);
            (0..parts).map(move |i| {
                (
                    from + (to - from) * i / parts,
                    from + (to - from) * (i + 1) / parts,
                )
            })
        })
        .collect()
}

pub fn speech_seconds(voice: &[Option<Point>]) -> f64 {
    speech_segments(voice)
        .iter()
        .map(|(from, to)| (to - from) as f64 / 10.0)
        .sum()
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Shares {
    /// Share of speech time (0-1) judged voice_buried.
    pub voice_buried: f64,
    pub voice_marginal: f64,
    pub balanced: f64,
    pub background_buried: f64,
    pub background_silent: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Scenario {
    /// Hypothetical gain applied to all background devices, dB. Raising the voice by the same amount is equivalent to the negative value.
    pub background_gain_db: f64,
    /// Mean voice clarity (0-1) over speech while the background is playing.
    pub voice_clarity: Option<f64>,
    pub shares: Shares,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RegionClarity {
    pub region: String,
    /// Voice clarity (0-1) counting only this frequency region. The lowest region is where the background covers the voice most.
    pub voice_clarity: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Excerpt {
    #[serde(skip)]
    pub from: usize,
    #[serde(skip)]
    pub to: usize,
    pub verdict: Verdict,
    pub voice_lufs: f64,
    pub background_lufs: f64,
    /// voice_lufs - background_lufs.
    pub difference_lu: f64,
    /// 0-1. Below 0.45 is poor, 0.75 and above is good (ANSI S3.5 SII scale).
    pub voice_clarity: f64,
    /// Share (0-1) of the background's time-frequency content that stands out from the voice.
    pub background_audibility: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Balance {
    /// Seconds of detected speech that could be compared with the background.
    pub speech_seconds: f64,
    /// Mean loudness of the voice while speaking, LUFS.
    pub voice_lufs: f64,
    /// Mean loudness of the background while the voice is speaking, LUFS.
    pub background_lufs_during_speech: f64,
    /// Mean loudness of the background while nobody is speaking, LUFS. Compare with background_lufs_during_speech to see whether ducking is in effect.
    pub background_lufs_without_speech: Option<f64>,
    /// Median over utterances of voice minus background loudness, LU.
    pub median_difference_lu: f64,
    /// Mean voice clarity (0-1) over speech while the background is playing. Null if the background was silent throughout.
    pub voice_clarity: Option<f64>,
    pub shares: Shares,
    pub clarity_by_frequency: Vec<RegionClarity>,
    /// The largest background gain change (dB) that keeps mean voice clarity at 0.75 or higher and voice_buried at 5% of speech time or less. Negative: lower the background (or raise the voice) by this much. Positive: the background has this much headroom. Null if no change within -24..+24 dB achieves it, or the background was silent.
    pub max_background_gain_db: Option<f64>,
    /// What would happen if the background gain were changed.
    pub scenarios: Vec<Scenario>,
    /// The worst utterances, up to the requested number for each direction.
    #[serde(skip)]
    pub excerpts: Vec<Excerpt>,
}

/// 背景音にあるゲインを掛けたと仮定したときの、全発話の判定結果。
struct Outcome {
    clarity: Option<f64>,
    shares: Shares,
}

fn outcome(segments: &[Segment], background_gain: f64) -> Outcome {
    let judged: Vec<_> = segments
        .iter()
        .map(|s| (s.judge(background_gain), s.hops()))
        .collect();
    let total: f64 = judged.iter().map(|(_, hops)| hops).sum();
    let hops_of = |v| {
        judged
            .iter()
            .filter(|((verdict, _), _)| *verdict == v)
            .map(|(_, hops)| hops)
            .sum::<f64>()
    };
    let share = |v| round(hops_of(v) / total, 3);
    let active = total - hops_of(Verdict::BackgroundSilent);
    let clarity = judged
        .iter()
        .filter(|((v, _), _)| *v != Verdict::BackgroundSilent);
    Outcome {
        clarity: (active > 0.0)
            .then(|| clarity.map(|((_, c), hops)| c * hops).sum::<f64>() / active),
        shares: Shares {
            voice_buried: share(Verdict::VoiceBuried),
            voice_marginal: share(Verdict::VoiceMarginal),
            balanced: share(Verdict::Balanced),
            background_buried: share(Verdict::BackgroundBuried),
            background_silent: share(Verdict::BackgroundSilent),
        },
    }
}

/// 声が十分聴き取れる範囲で、背景音に掛けられる最大のゲイン (0.5dB 刻み)。
fn max_background_gain(segments: &[Segment]) -> Option<f64> {
    let acceptable = |half_db: i32| {
        let outcome = outcome(segments, half_db as f64 / 2.0);
        outcome.clarity.is_none_or(|c| c >= CLARITY_GOOD) && outcome.shares.voice_buried <= 0.05
    };
    // ゲインを上げるほど声は聴き取りにくくなるので二分探索できる。
    let (mut ok, mut ng) = (-48, 49);
    if !acceptable(ok) {
        return None;
    }
    while ng - ok > 1 {
        let mid = (ok + ng).div_euclid(2);
        if acceptable(mid) { ok = mid } else { ng = mid }
    }
    Some(ok as f64 / 2.0)
}

/// `voice` と `backgrounds` は同じ時間範囲を切り出したもの。発話が無ければ `None`。
/// `gains_db` は `voice`、`backgrounds` の順に加える仮定のゲイン。
pub fn analyze(
    voice: &[Option<Point>],
    backgrounds: &[Vec<Option<Point>>],
    voice_gain_db: f64,
    background_gains_db: &[f64],
    max_excerpts: usize,
) -> Option<Balance> {
    let spreading = Spreading::new();
    let voice_gain = db_to_power(voice_gain_db);
    let background_gains: Vec<f64> = background_gains_db
        .iter()
        .map(|g| db_to_power(*g))
        .collect();
    // 計測できている背景デバイスの合計。どれも計測していない hop は比較に使わない。
    let background_at = |hop: usize| -> Option<(f64, [f64; BANDS])> {
        let mut total: Option<(f64, [f64; BANDS])> = None;
        for (points, gain) in backgrounds.iter().zip(&background_gains) {
            if let Some(p) = &points[hop] {
                let (power, bands) = total.get_or_insert((0.0, [0.0; BANDS]));
                *power += db_to_power(p.loudness()) * gain;
                bands
                    .iter_mut()
                    .zip(p.band_powers())
                    .for_each(|(sum, p)| *sum += p * gain);
            }
        }
        total
    };

    let mut spoken = vec![false; voice.len()];
    let mut segments = Vec::new();
    for (from, to) in speech_segments(voice) {
        spoken[from..to].fill(true);
        let hops: Vec<_> = (from..to)
            .filter_map(|i| Some((voice[i]?, background_at(i)?)))
            .collect();
        if hops.is_empty() {
            continue;
        }
        let count = hops.len() as f64;
        let mean_bands = |bands: &dyn Fn(usize) -> [f64; BANDS]| {
            let mut mean = [0.0; BANDS];
            for i in 0..hops.len() {
                mean.iter_mut()
                    .zip(bands(i))
                    .for_each(|(sum, p)| *sum += p / count);
            }
            mean
        };
        let voice_bands = mean_bands(&|i| hops[i].0.band_powers().map(|p| p * voice_gain));
        let background_bands = mean_bands(&|i| hops[i].1.1);
        let loudest = background_bands.iter().copied().fold(0.0, f64::max);
        let relevant = background_bands.map(|p| p > loudest * db_to_power(-RELEVANT_BAND_RANGE_DB));

        let voice_total: f64 = voice_bands.iter().sum();
        let lingering = spreading.apply(&voice_bands).map(|p| {
            p * db_to_power(FORWARD_MASKING_DB) + voice_total * db_to_power(AMBIENT_FLOOR_DB)
        });

        let mut voice_snr = SnrHistogram::new();
        let mut region_sums = [(0.0, 0.0); 3];
        let mut background_snr = SnrHistogram::new();
        for (point, (_, bands)) in &hops {
            let masker = spreading.apply(bands);
            for (i, weight) in IMPORTANCE.iter().enumerate() {
                let band = FIRST_SPEECH_BAND + i;
                let snr = voice_snr.add(voice_bands[band], masker[band], *weight);
                let (sum, total) = &mut region_sums[region(i)];
                *sum += band_audibility(snr) * weight;
                *total += weight;
            }
            let masker = spreading.apply(&point.band_powers().map(|p| p * voice_gain));
            for band in (0..BANDS).filter(|b| relevant[*b]) {
                background_snr.add(bands[band], masker[band] + lingering[band], 1.0);
            }
        }
        segments.push(Segment {
            from,
            to,
            voice_power: hops
                .iter()
                .map(|(p, _)| db_to_power(p.loudness()) * voice_gain)
                .sum::<f64>()
                / count,
            background_power: hops.iter().map(|(_, (power, _))| power).sum::<f64>() / count,
            voice_snr,
            region_clarity: region_sums.map(|(sum, total)| sum / total),
            background_snr,
        });
    }
    if segments.is_empty() {
        return None;
    }

    let quiet: Vec<f64> = (0..voice.len())
        .filter(|i| !spoken[*i] && voice[*i].is_some())
        .filter_map(|i| Some(background_at(i)?.0))
        .collect();
    let current = outcome(&segments, 0.0);
    let active: Vec<&Segment> = segments
        .iter()
        .filter(|s| s.judge(0.0).0 != Verdict::BackgroundSilent)
        .collect();
    let active_hops: f64 = active.iter().map(|s| s.hops()).sum();
    let hops: f64 = segments.iter().map(Segment::hops).sum();
    let mean_power =
        |f: &dyn Fn(&Segment) -> f64| segments.iter().map(|s| f(s) * s.hops()).sum::<f64>() / hops;
    let mut differences: Vec<f64> = segments
        .iter()
        .map(|s| power_to_db(s.voice_power) - power_to_db(s.background_power))
        .collect();

    Some(Balance {
        speech_seconds: round(hops / 10.0, 1),
        voice_lufs: round(power_to_db(mean_power(&|s| s.voice_power)), 1),
        background_lufs_during_speech: round(power_to_db(mean_power(&|s| s.background_power)), 1),
        background_lufs_without_speech: (!quiet.is_empty()).then(|| {
            round(
                power_to_db(quiet.iter().sum::<f64>() / quiet.len() as f64),
                1,
            )
        }),
        median_difference_lu: round(percentile(&mut differences, 0.5), 1),
        voice_clarity: current.clarity.map(|c| round(c, 2)),
        shares: current.shares,
        clarity_by_frequency: REGIONS
            .iter()
            .enumerate()
            .filter(|_| !active.is_empty())
            .map(|(i, name)| RegionClarity {
                region: name.to_string(),
                voice_clarity: round(
                    active
                        .iter()
                        .map(|s| s.region_clarity[i] * s.hops())
                        .sum::<f64>()
                        / active_hops,
                    2,
                ),
            })
            .collect(),
        max_background_gain_db: current.clarity.and_then(|_| max_background_gain(&segments)),
        scenarios: SCENARIO_GAINS
            .iter()
            .map(|&gain| {
                let outcome = outcome(&segments, gain);
                Scenario {
                    background_gain_db: gain,
                    voice_clarity: outcome.clarity.map(|c| round(c, 2)),
                    shares: outcome.shares,
                }
            })
            .collect(),
        excerpts: excerpts(&segments, max_excerpts),
    })
}

/// 声が聴き取りにくい発話と背景音が埋もれている発話を、それぞれ悪い順に `max` 件まで。
fn excerpts(segments: &[Segment], max: usize) -> Vec<Excerpt> {
    let all = segments.iter().map(|s| {
        let (voice, background) = (power_to_db(s.voice_power), power_to_db(s.background_power));
        let (verdict, clarity) = s.judge(0.0);
        Excerpt {
            from: s.from,
            to: s.to,
            verdict,
            voice_lufs: round(voice, 1),
            background_lufs: round(background, 1),
            difference_lu: round(voice - background, 1),
            voice_clarity: round(clarity, 2),
            background_audibility: round(s.background_audibility(0.0), 2),
        }
    });
    let (mut hard_to_hear, rest): (Vec<_>, Vec<_>) =
        all.partition(|e| matches!(e.verdict, Verdict::VoiceBuried | Verdict::VoiceMarginal));
    let mut covered: Vec<_> = rest
        .into_iter()
        .filter(|e| e.verdict == Verdict::BackgroundBuried)
        .collect();
    hard_to_hear.sort_by(|a, b| a.voice_clarity.total_cmp(&b.voice_clarity));
    covered.sort_by(|a, b| b.difference_lu.total_cmp(&a.difference_lu));
    hard_to_hear
        .into_iter()
        .take(max)
        .chain(covered.into_iter().take(max))
        .collect()
}

pub fn round(value: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    // 0.0 を足すのは -0.0 を 0.0 にするため。
    (value * scale).round() / scale + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 声に近い、500Hz を中心に両側へ落ちていくスペクトル。
    fn speech_shape(band: usize) -> f64 {
        -((band as f64 - 10.0).abs()) * 1.5
    }

    /// 100Hz 以下に集中したスペクトル。
    fn bass_shape(band: usize) -> f64 {
        if band <= 3 {
            0.0
        } else {
            -6.0 * (band - 3) as f64
        }
    }

    fn point(lufs: f64, voice: f32, shape: fn(usize) -> f64) -> Option<Point> {
        let total: f64 = (0..BANDS).map(|b| db_to_power(shape(b))).sum();
        Some(Point::new(
            lufs,
            lufs,
            voice,
            std::array::from_fn(|b| lufs + shape(b) - power_to_db(total)),
        ))
    }

    /// 2 秒話して 1 秒黙る、を 10 回。話している間も 0.5 秒に 1 回は音節の切れ目がある。
    fn talking(lufs: f64) -> Vec<Option<Point>> {
        (0..300)
            .map(|i| match i % 30 {
                20.. => point(-90.0, 0.0, speech_shape),
                n if n % 5 == 2 => point(lufs - 30.0, 0.9, speech_shape),
                _ => point(lufs, 0.9, speech_shape),
            })
            .collect()
    }

    /// `talking` の切れ目の分だけ下がる平均ラウドネス。
    const PAUSE_LOSS: f64 = 0.97;

    fn steady(lufs: f64, shape: fn(usize) -> f64) -> Vec<Option<Point>> {
        vec![point(lufs, 0.0, shape); 300]
    }

    fn run(voice: &[Option<Point>], background: Vec<Option<Point>>) -> Balance {
        analyze(voice, &[background], 0.0, &[0.0], 5).unwrap()
    }

    #[test]
    fn finds_utterances_and_ignores_short_noises() {
        let mut voice = talking(-20.0);
        voice[22] = point(-20.0, 0.9, speech_shape);
        let segments = speech_segments(&voice);
        // 22 番だけの音は直前の発話と 0.5 秒以内なのでつながる。
        assert_eq!(segments[0], (0, 23));
        assert_eq!(segments[2], (60, 80));

        let mut noise = vec![None; 100];
        noise[50] = point(-20.0, 0.9, speech_shape);
        assert!(speech_segments(&noise).is_empty());

        let long = vec![point(-20.0, 0.9, speech_shape); 250];
        assert_eq!(speech_segments(&long), [(0, 83), (83, 166), (166, 250)]);
    }

    #[test]
    fn verdict_moves_from_voice_buried_to_background_buried() {
        let voice = talking(-20.0);
        for (background, expected) in [
            (-15.0, Verdict::VoiceBuried),
            (-23.0, Verdict::VoiceMarginal),
            (-32.0, Verdict::Balanced),
            (-46.0, Verdict::BackgroundBuried),
            (-90.0, Verdict::BackgroundSilent),
        ] {
            let result = run(&voice, steady(background, speech_shape));
            let share = match expected {
                Verdict::VoiceBuried => result.shares.voice_buried,
                Verdict::VoiceMarginal => result.shares.voice_marginal,
                Verdict::Balanced => result.shares.balanced,
                Verdict::BackgroundBuried => result.shares.background_buried,
                Verdict::BackgroundSilent => result.shares.background_silent,
            };
            assert_eq!(share, 1.0, "{background} LUFS: {result:?}");
            assert_eq!(result.speech_seconds, 20.0);
            assert!((result.median_difference_lu - (-20.0 - PAUSE_LOSS - background)).abs() < 0.11);
        }
    }

    #[test]
    fn bass_hides_the_voice_less_than_the_same_loudness_in_the_speech_range() {
        let voice = talking(-20.0);
        let speech_like = run(&voice, steady(-20.0, speech_shape))
            .voice_clarity
            .unwrap();
        let bass = run(&voice, steady(-20.0, bass_shape))
            .voice_clarity
            .unwrap();
        // 同じスペクトルで SN 比 0dB なら SII は約 0.5。
        assert!((0.40..=0.52).contains(&speech_like), "{speech_like}");
        assert!(bass > 0.8, "{bass}");
    }

    #[test]
    fn suggested_gain_actually_reaches_the_target() {
        let voice = talking(-20.0);
        let background = steady(-18.0, speech_shape);
        let gain = run(&voice, background.clone())
            .max_background_gain_db
            .unwrap();
        assert!((-14.0..-6.0).contains(&gain), "{gain}");
        let after =
            |gain| analyze(&voice, std::slice::from_ref(&background), 0.0, &[gain], 0).unwrap();
        assert!(after(gain).voice_clarity.unwrap() >= CLARITY_GOOD - 0.005);
        assert!(after(gain + 1.0).voice_clarity.unwrap() < CLARITY_GOOD);
        // 声を上げるのも、背景を同じだけ下げるのも同じ結果になる。
        let raised = analyze(&voice, std::slice::from_ref(&background), -gain, &[0.0], 0).unwrap();
        assert_eq!(raised.voice_clarity, after(gain).voice_clarity);
    }

    #[test]
    fn scenario_table_matches_actually_applying_the_gain() {
        let voice = talking(-20.0);
        let background = steady(-20.0, speech_shape);
        let table = run(&voice, background.clone()).scenarios;
        for scenario in table {
            let applied = analyze(
                &voice,
                std::slice::from_ref(&background),
                0.0,
                &[scenario.background_gain_db],
                0,
            )
            .unwrap();
            assert!(
                (applied.voice_clarity.unwrap() - scenario.voice_clarity.unwrap()).abs() <= 0.02
            );
        }
    }

    #[test]
    fn backgrounds_are_summed_and_unmeasured_ones_are_skipped() {
        let voice = talking(-20.0);
        let one = steady(-30.0, speech_shape);
        let sum = analyze(&voice, &[one.clone(), one.clone()], 0.0, &[0.0, 0.0], 0).unwrap();
        assert!((sum.background_lufs_during_speech + 27.0).abs() < 0.11);
        let partly = analyze(&voice, &[one, vec![None; 300]], 0.0, &[0.0, 0.0], 0).unwrap();
        assert!((partly.background_lufs_during_speech + 30.0).abs() < 0.11);
        assert!(analyze(&voice, &[vec![None; 300]], 0.0, &[0.0], 0).is_none());
        assert!(
            analyze(&steady(-20.0, speech_shape), &[voice], 0.0, &[0.0], 0).is_none(),
            "発話なし"
        );
    }

    #[test]
    fn excerpts_point_at_the_loud_moment() {
        let voice = talking(-20.0);
        let mut background = steady(-35.0, speech_shape);
        background[120..150].fill(point(-10.0, 0.0, speech_shape));
        let result = run(&voice, background);
        assert_eq!(result.excerpts.len(), 1);
        let excerpt = &result.excerpts[0];
        assert_eq!(
            (excerpt.from, excerpt.to, excerpt.verdict),
            (120, 140, Verdict::VoiceBuried)
        );
        assert!((excerpt.difference_lu + 10.0 + PAUSE_LOSS).abs() < 0.11);
        assert_eq!(result.shares.voice_buried, 0.1);
    }
}
