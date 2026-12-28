//! 声を混ぜた後の音 (ミックス) の中で、声が負けていないかを推定する。
//!
//! 声だけのチャンネルは「いま喋っているか」を知るためだけに使い、音量はミックスの側で測る。
//! 喋っている間のミックスが、その前後の誰も喋っていない時間より何 LU 上がったかを見る。
//! 声とそれ以外が同じ強さなら 3 LU 上がり、声が 6 dB 弱ければ 1 LU しか上がらない。

use schemars::JsonSchema;
use serde::Serialize;

use crate::history::{Point, db_to_power, percentile, power_to_db};

/// 上がり幅がこれより小さければ、声は埋もれているとみなす (LU)。
const RISE_BURIED: f64 = 1.0;
/// 上がり幅がこれ以上なら、声は負けていないとみなす (LU)。
const RISE_CLEAR: f64 = 3.0;
/// 上がり幅がこれ以上なら、声以外のほうが埋もれているとみなす (LU)。
const RISE_OVERWHELMING: f64 = 15.0;
/// これより小さい音は鳴っていないものとして扱う (LUFS)。
const ACTIVE_LUFS: f64 = -60.0;

const VOICE_THRESHOLD: f32 = 0.5;
const MAX_PAUSE_HOPS: usize = 5;
const MIN_SPEECH_HOPS: usize = 3;
const MAX_SEGMENT_HOPS: usize = 100;

/// 声とミックスは別の経路で届くので、発話の前後のこの範囲は「誰も喋っていない」に含めない。
const GUARD_HOPS: usize = 3;
/// 比べる相手にする、誰も喋っていない時間。発話に近いところから集める。
const REFERENCE_HOPS: usize = 50;
const MIN_REFERENCE_HOPS: usize = 10;
const MAX_REFERENCE_DISTANCE: usize = 600;
/// 音が加われば大きくなるはずなので、喋っている間よりこれだけ大きい側は、別の場面とみなす (LU)。
const SCENE_CHANGE: f64 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The mix rises by less than 1 LU: the voice is at least 6 dB weaker than everything else.
    VoiceBuried,
    /// The mix rises by 1-3 LU, or by no more than it fluctuates anyway: the voice is losing or cannot be told apart.
    VoiceMarginal,
    /// The mix clearly rises by 3 LU or more: the voice is at least as strong as everything else together.
    Balanced,
    /// The mix rises by 15 LU or more: everything else is hard to hear while the voice speaks.
    BackgroundBuried,
    /// Nothing but the voice is playing.
    BackgroundSilent,
}

/// `fluctuation` は、声と関係なく起こり得る変化の大きさ。
fn judge(rise: f64, fluctuation: f64) -> Verdict {
    if rise < RISE_BURIED {
        Verdict::VoiceBuried
    } else if rise < RISE_CLEAR || rise <= fluctuation {
        Verdict::VoiceMarginal
    } else if rise < RISE_OVERWHELMING {
        Verdict::Balanced
    } else {
        Verdict::BackgroundBuried
    }
}

pub fn is_speaking(point: &Option<Point>) -> bool {
    point.is_some_and(|p| p.voice() >= VOICE_THRESHOLD && p.loudness() > ACTIVE_LUFS)
}

/// 発話区間 (最長 10 秒) を hop 番号の範囲で返す。
fn speech_segments(voice: &[Option<Point>]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, _) in voice.iter().enumerate().filter(|(_, p)| is_speaking(p)) {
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

fn speech_seconds(voice: &[Option<Point>]) -> f64 {
    speech_segments(voice)
        .iter()
        .map(|(from, to)| (to - from) as f64 / 10.0)
        .sum()
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Shares {
    /// Share of judged speech time (0-1) with the verdict voice_buried.
    pub voice_buried: f64,
    pub voice_marginal: f64,
    pub balanced: f64,
    pub background_buried: f64,
    pub background_silent: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Excerpt {
    #[serde(skip)]
    pub from: usize,
    #[serde(skip)]
    pub to: usize,
    pub verdict: Verdict,
    pub mix_lufs_while_speaking: f64,
    /// Loudness of the mix in the closest moments without speech.
    pub mix_lufs_without_speech: f64,
    /// The difference of the two.
    pub rise_lu: f64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Balance {
    /// The answer for the whole range, from median_rise_lu.
    pub verdict: Verdict,
    /// How much louder the mix gets while this voice speaks: the median over utterances, weighted by their length. Null if nothing but the voice was playing.
    pub median_rise_lu: Option<f64>,
    /// How much the mix moves by itself from one moment without speech to the next. A single utterance whose rise is not above this proves little; the median over many utterances is more reliable. Null if there was too little time without speech to tell.
    pub usual_fluctuation_lu: Option<f64>,
    pub mix_lufs_while_speaking: f64,
    pub mix_lufs_without_speech: f64,
    /// Estimated strength of the voice inside the mix relative to everything else, LU, derived from median_rise_lu. Null if the rise is too small to estimate it (the voice is then about 9 dB or more below the rest).
    pub voice_minus_rest_lu: Option<f64>,
    pub shares: Shares,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Analysis {
    /// Seconds of speech detected on the microphone.
    pub speech_seconds: f64,
    /// Seconds of it that could be judged. The rest had no moment without speech within 60 s to compare with, coincided with a louder voice on another microphone, or the mix was not measured. The fewer there are, the less the result can be trusted: below about 30 s, treat it as a first impression.
    pub judged_seconds: f64,
    /// Null if nothing could be judged.
    pub balance: Option<Balance>,
    /// 悪い順。
    #[serde(skip)]
    pub excerpts: Vec<Excerpt>,
}

struct Utterance {
    from: usize,
    to: usize,
    speaking: f64,
    reference: f64,
}

impl Utterance {
    fn rise(&self) -> f64 {
        power_to_db(self.speaking) - power_to_db(self.reference)
    }

    fn verdict(&self, fluctuation: f64) -> Verdict {
        if power_to_db(self.reference) < ACTIVE_LUFS {
            Verdict::BackgroundSilent
        } else {
            judge(self.rise(), fluctuation)
        }
    }

    fn hops(&self) -> f64 {
        (self.to - self.from) as f64
    }
}

/// 誰も喋っていない時間のミックス。
struct Quiet<'a> {
    mix: &'a [Option<Point>],
    /// hop 番号。昇順。
    hops: Vec<usize>,
}

impl Quiet<'_> {
    /// `from..to` に近いところから集めた平均パワー。`here` は `from..to` のパワー。
    ///
    /// 前後の片方だけが `here` より明らかに大きければ、場面が変わったとみて、もう片方だけを使う。
    fn near(&self, from: usize, to: usize, here: f64) -> Option<f64> {
        let before = &self.hops[..self.hops.partition_point(|i| *i < from)];
        let after = &self.hops[self.hops.partition_point(|i| *i < to)..];
        let before = before.iter().rev().map(|i| (from - i, *i));
        let after = after.iter().map(|i| (i + 1 - to, *i));
        let mut near: Vec<_> = before
            .take(REFERENCE_HOPS)
            .chain(after.take(REFERENCE_HOPS))
            .filter(|(distance, _)| *distance <= MAX_REFERENCE_DISTANCE)
            .collect();
        near.sort_unstable();
        near.truncate(REFERENCE_HOPS);
        if near.len() < MIN_REFERENCE_HOPS {
            return None;
        }
        let mean = |side: fn(usize, usize) -> bool| {
            let hops = near.iter().map(|(_, i)| *i).filter(|i| side(*i, from));
            mean_power(self.mix, hops)
        };
        let limit = here * db_to_power(SCENE_CHANGE);
        match (mean(|i, from| i < from), mean(|i, from| i >= from)) {
            (Some(before), Some(after)) if (before > limit) != (after > limit) => {
                Some(before.min(after))
            }
            _ => mean(|_, _| true),
        }
    }

    /// 声と関係のない 1 秒ごとの変化の大きさ (LU)。発話と同じ比べ方で求め、標準偏差に相当する位置をとる。
    fn fluctuation(&self) -> Option<f64> {
        let mut changes: Vec<f64> = self
            .hops
            .as_chunks::<10>()
            .0
            .iter()
            .map(|chunk| (chunk[0], chunk[9] + 1))
            .filter(|(from, to)| to - from == 10)
            .filter_map(|(from, to)| {
                let here = mean_power(self.mix, from..to)?;
                let near = power_to_db(self.near(from, to, here)?);
                (near >= ACTIVE_LUFS).then_some((power_to_db(here) - near).abs())
            })
            .collect();
        (changes.len() >= 5).then(|| percentile(&mut changes, 0.68))
    }
}

fn mean_power(points: &[Option<Point>], hops: impl Iterator<Item = usize>) -> Option<f64> {
    let (mut sum, mut count) = (0.0, 0);
    for point in hops.filter_map(|i| points[i]) {
        sum += db_to_power(point.loudness());
        count += 1;
    }
    (count > 0).then(|| sum / count as f64)
}

/// 引数はどれも同じ時間範囲を切り出したもの。`others` は `voice` 以外の声のチャンネル。
pub fn analyze(
    mix: &[Option<Point>],
    voice: &[Option<Point>],
    others: &[&[Option<Point>]],
    max_excerpts: usize,
) -> Analysis {
    let segments = speech_segments(voice);
    let mut quiet = vec![true; mix.len()];
    for (from, to) in others
        .iter()
        .flat_map(|other| speech_segments(other))
        .chain(segments.iter().copied())
    {
        quiet[from.saturating_sub(GUARD_HOPS)..(to + GUARD_HOPS).min(mix.len())].fill(false);
    }
    let quiet = Quiet {
        mix,
        hops: (0..mix.len())
            .filter(|i| quiet[*i] && mix[*i].is_some() && voice[*i].is_some())
            .collect(),
    };

    // ほかの人のほうが大きく喋っている間は、上がった分がこの声によるものか分からない。
    // 隣の人の声を拾っただけのときも、ここで除かれる。
    let drowned = |i: usize| {
        others.iter().any(|other| {
            is_speaking(&other[i])
                && other[i].map(|p| p.loudness()) > voice[i].map(|p| p.loudness())
        })
    };
    let utterances: Vec<Utterance> = segments
        .iter()
        .filter_map(|&(from, to)| {
            let hops: Vec<usize> = (from..to)
                .filter(|i| mix[*i].is_some() && !drowned(*i))
                .collect();
            (hops.len() >= MIN_SPEECH_HOPS).then_some(())?;
            let speaking = mean_power(mix, hops.into_iter())?;
            Some(Utterance {
                from,
                to,
                speaking,
                reference: quiet.near(from, to, speaking)?,
            })
        })
        .collect();

    let fluctuation = quiet.fluctuation();
    Analysis {
        speech_seconds: round(speech_seconds(voice), 1),
        judged_seconds: round(utterances.iter().map(|u| u.hops() / 10.0).sum(), 1),
        balance: (!utterances.is_empty()).then(|| summarize(&utterances, fluctuation)),
        excerpts: excerpts(&utterances, fluctuation.unwrap_or(0.0), max_excerpts),
    }
}

fn summarize(utterances: &[Utterance], fluctuation: Option<f64>) -> Balance {
    let noise = fluctuation.unwrap_or(0.0);
    let total: f64 = utterances.iter().map(Utterance::hops).sum();
    let share = |verdict| {
        let hops = utterances
            .iter()
            .filter(|u| u.verdict(noise) == verdict)
            .map(Utterance::hops);
        round(hops.sum::<f64>() / total, 3)
    };
    let mean =
        |f: fn(&Utterance) -> f64| utterances.iter().map(|u| f(u) * u.hops()).sum::<f64>() / total;
    let mut rises: Vec<(f64, f64)> = utterances
        .iter()
        .filter(|u| u.verdict(noise) != Verdict::BackgroundSilent)
        .map(|u| (u.rise(), u.hops()))
        .collect();
    let median = weighted_median(&mut rises);
    // 発話ごとの揺れは、数が多いほど打ち消し合う。長さが偏っていれば、その分だけ少なく数える。
    let hops: f64 = rises.iter().map(|(_, hops)| hops).sum();
    let count = hops.powi(2) / rises.iter().map(|(_, hops)| hops.powi(2)).sum::<f64>();
    let noise_of_median = noise / count.sqrt();
    Balance {
        verdict: median.map_or(Verdict::BackgroundSilent, |rise| {
            judge(rise, noise_of_median)
        }),
        median_rise_lu: median.map(|rise| round(rise, 1)),
        usual_fluctuation_lu: fluctuation.map(|lu| round(lu, 1)),
        mix_lufs_while_speaking: round(power_to_db(mean(|u| u.speaking)), 1),
        mix_lufs_without_speech: round(power_to_db(mean(|u| u.reference)), 1),
        voice_minus_rest_lu: median
            .filter(|rise| *rise >= 0.5)
            .map(|rise| round(power_to_db(db_to_power(rise) - 1.0), 1)),
        shares: Shares {
            voice_buried: share(Verdict::VoiceBuried),
            voice_marginal: share(Verdict::VoiceMarginal),
            balanced: share(Verdict::Balanced),
            background_buried: share(Verdict::BackgroundBuried),
            background_silent: share(Verdict::BackgroundSilent),
        },
    }
}

/// `(値, 重み)` の中央値。
fn weighted_median(values: &mut [(f64, f64)]) -> Option<f64> {
    values.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut left = values.iter().map(|(_, weight)| weight).sum::<f64>() / 2.0;
    values.iter().find_map(|(value, weight)| {
        left -= weight;
        (left <= 0.0).then_some(*value)
    })
}

/// 声が負けている発話と声以外が埋もれている発話を、それぞれ悪い順に `max` 件まで。
fn excerpts(utterances: &[Utterance], fluctuation: f64, max: usize) -> Vec<Excerpt> {
    let mut sorted: Vec<_> = utterances.iter().collect();
    sorted.sort_by(|a, b| a.rise().total_cmp(&b.rise()));
    let excerpt = |u: &Utterance| Excerpt {
        from: u.from,
        to: u.to,
        verdict: u.verdict(fluctuation),
        mix_lufs_while_speaking: round(power_to_db(u.speaking), 1),
        mix_lufs_without_speech: round(power_to_db(u.reference), 1),
        rise_lu: round(u.rise(), 1),
    };
    let losing = sorted
        .iter()
        .map(|u| excerpt(u))
        .filter(|e| matches!(e.verdict, Verdict::VoiceBuried | Verdict::VoiceMarginal));
    let overwhelming = sorted
        .iter()
        .rev()
        .map(|u| excerpt(u))
        .filter(|e| e.verdict == Verdict::BackgroundBuried);
    losing.take(max).chain(overwhelming.take(max)).collect()
}

pub fn round(value: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    // 0.0 を足すのは -0.0 を 0.0 にするため。
    (value * scale).round() / scale + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(lufs: f64, voice: f32) -> Option<Point> {
        Some(Point::new(lufs, lufs, voice))
    }

    /// 2 秒話して 3 秒黙る、を 20 回。
    fn talking(lufs: f64) -> Vec<Option<Point>> {
        (0..1000)
            .map(|i| match i % 50 {
                0..20 => point(lufs, 0.9),
                _ => point(-90.0, 0.0),
            })
            .collect()
    }

    /// `voices` を `gain` dB で混ぜたもの。`rest` は hop ごとの声以外の音量。
    fn mix(
        voices: &[&[Option<Point>]],
        gain: f64,
        rest: impl Fn(usize) -> f64,
    ) -> Vec<Option<Point>> {
        (0..voices[0].len())
            .map(|i| {
                let voice: f64 = voices
                    .iter()
                    .filter_map(|v| v[i])
                    .map(|p| db_to_power(p.loudness() + gain))
                    .sum();
                point(power_to_db(voice + db_to_power(rest(i))), 0.0)
            })
            .collect()
    }

    fn balance(mix: &[Option<Point>], voice: &[Option<Point>]) -> Balance {
        analyze(mix, voice, &[], 5).balance.unwrap()
    }

    #[test]
    fn finds_utterances_and_ignores_short_noises() {
        let mut voice = talking(-20.0);
        voice[22] = point(-20.0, 0.9);
        let segments = speech_segments(&voice);
        // 22 番だけの音は直前の発話と 0.5 秒以内なのでつながる。
        assert_eq!(segments[0], (0, 23));
        assert_eq!(segments[2], (100, 120));

        let mut noise = vec![None; 100];
        noise[50] = point(-20.0, 0.9);
        assert!(speech_segments(&noise).is_empty());

        let long = vec![point(-20.0, 0.9); 250];
        assert_eq!(speech_segments(&long), [(0, 83), (83, 166), (166, 250)]);
    }

    #[test]
    fn verdict_follows_how_much_the_mix_rises() {
        let voice = talking(-20.0);
        for (rest, rise, expected) in [
            (-12.0, 0.6, Verdict::VoiceBuried),
            (-17.0, 1.8, Verdict::VoiceMarginal),
            (-20.0, 3.0, Verdict::Balanced),
            (-30.0, 10.4, Verdict::Balanced),
            (-40.0, 20.0, Verdict::BackgroundBuried),
        ] {
            let result = balance(&mix(&[&voice], 0.0, |_| rest), &voice);
            assert_eq!(result.verdict, expected, "{rest}: {result:?}");
            assert_eq!(result.median_rise_lu, Some(rise), "{rest}");
            let ratio = result.voice_minus_rest_lu.unwrap();
            assert!((ratio - (-20.0 - rest)).abs() < 0.2, "{rest}: {ratio}");
            assert_eq!(result.usual_fluctuation_lu, Some(0.0));
        }
        let alone = balance(&mix(&[&voice], 0.0, |_| -90.0), &voice);
        assert_eq!(alone.verdict, Verdict::BackgroundSilent);
        assert_eq!(alone.median_rise_lu, None);
    }

    /// 声のチャンネルの音量そのものは結果に影響しない。効くのはミックスの中での大きさだけ。
    #[test]
    fn level_of_the_voice_channel_does_not_matter() {
        let (loud, quiet) = (talking(-15.0), talking(-45.0));
        let a = balance(&mix(&[&loud], -5.0, |_| -25.0), &loud);
        let b = balance(&mix(&[&quiet], 25.0, |_| -25.0), &quiet);
        assert_eq!(a.median_rise_lu, b.median_rise_lu);
    }

    /// 声がまったく乗っていないミックスは、ゲーム音がどう動いていても「負けていない」にならない。
    #[test]
    fn brief_sounds_do_not_outweigh_a_long_utterance() {
        // 3 秒話して声が埋もれ、その後の短い相槌だけ、たまたま鳴った効果音と重なる。
        let mut voice = vec![point(-20.0, 0.1); 200];
        voice[60..90].fill(point(-20.0, 0.9));
        voice[140..144].fill(point(-20.0, 0.9));
        let rest = |i| {
            if (140..144).contains(&i) {
                -16.0
            } else {
                -20.0
            }
        };
        let result = balance(
            &(0..200).map(|i| point(rest(i), 0.0)).collect::<Vec<_>>(),
            &voice,
        );
        assert_eq!(result.verdict, Verdict::VoiceBuried, "{result:?}");
    }

    #[test]
    fn movement_of_the_game_is_not_mistaken_for_the_voice() {
        let voice = talking(-20.0);
        // 1.7 秒ごとに 12 LU の幅で跳ねるゲーム音。
        let game = |i: usize| -30.0 + ((i / 17 * 7919) % 13) as f64;
        let without = balance(&mix(&[&voice], -60.0, game), &voice);
        assert!(without.usual_fluctuation_lu.unwrap() > 2.0, "{without:?}");
        assert!(
            matches!(
                without.verdict,
                Verdict::VoiceBuried | Verdict::VoiceMarginal
            ),
            "{without:?}"
        );
        let with = balance(&mix(&[&voice], 5.0, game), &voice);
        assert_eq!(with.verdict, Verdict::Balanced, "{with:?}");
    }

    #[test]
    fn mix_may_lag_slightly_behind_the_voice() {
        let voice = talking(-20.0);
        let mut late = mix(&[&voice], 0.0, |_| -25.0);
        late.rotate_right(3);
        let result = balance(&late, &voice);
        assert!(
            (result.median_rise_lu.unwrap() - 6.2).abs() < 0.8,
            "{result:?}"
        );
    }

    #[test]
    fn voices_are_told_apart_and_bleed_is_ignored() {
        let mut a = talking(-20.0);
        // b は a が黙っている間に 1.2 秒だけ話す。a のマイクは b の声も小さく拾う。
        let mut b = vec![point(-90.0, 0.0); 1000];
        for i in (0..1000).filter(|i| (26..38).contains(&(i % 50))) {
            b[i] = point(-20.0, 0.9);
            a[i] = point(-45.0, 0.9);
        }
        let quiet_b: Vec<_> = b
            .iter()
            .map(|p| p.map(|p| Point::new(p.loudness() - 12.0, -20.0, p.voice())))
            .collect();
        let mix = mix(&[&a, &quiet_b], 0.0, |_| -25.0);
        let of_a = analyze(&mix, &a, &[&b], 5);
        let of_b = analyze(&mix, &b, &[&a], 5);
        assert_eq!(of_a.balance.unwrap().verdict, Verdict::Balanced);
        assert_eq!(of_b.balance.unwrap().verdict, Verdict::VoiceBuried);
        assert_eq!(of_b.judged_seconds, 24.0);
        assert!((of_a.speech_seconds, of_a.judged_seconds) == (64.0, 40.0));
    }

    #[test]
    fn speech_without_anything_to_compare_with_is_not_judged() {
        let voice = vec![point(-20.0, 0.9); 1000];
        let nonstop = analyze(&mix(&[&voice], 0.0, |_| -25.0), &voice, &[], 5);
        assert_eq!(
            (nonstop.speech_seconds, nonstop.judged_seconds),
            (100.0, 0.0)
        );
        assert!(nonstop.balance.is_none() && nonstop.excerpts.is_empty());

        let voice = talking(-20.0);
        let unmeasured = analyze(&vec![None; 1000], &voice, &[], 5);
        assert!(unmeasured.balance.is_none());
        let silent = analyze(&mix(&[&voice], 0.0, |_| -25.0), &vec![None; 1000], &[], 5);
        assert!(silent.balance.is_none());
    }

    #[test]
    fn excerpts_point_at_the_loud_scene() {
        let voice = talking(-20.0);
        let scene = |i: usize| if (400..600).contains(&i) { -8.0 } else { -30.0 };
        let result = analyze(&mix(&[&voice], 0.0, scene), &voice, &[], 3);
        assert_eq!(result.excerpts.len(), 3);
        for excerpt in &result.excerpts {
            assert!((400..600).contains(&excerpt.from), "{excerpt:?}");
            assert_eq!(excerpt.verdict, Verdict::VoiceBuried);
            assert_eq!(excerpt.to - excerpt.from, 20);
        }
        let balance = result.balance.unwrap();
        assert_eq!(balance.verdict, Verdict::Balanced);
        // うるさい場面の 4 回のうち、始まった瞬間の 1 回は前後のどちらと比べるべきか決まらない。
        assert_eq!(balance.shares.voice_buried, 0.15);
    }
}
