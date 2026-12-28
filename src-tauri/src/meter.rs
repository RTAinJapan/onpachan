//! 1 デバイス分の音声を 100ms ごとの `Point` に変換する。

use audioadapter_buffers::direct::InterleavedSlice;
use ebur128::{Channel, EbuR128, Mode};
use rubato::{Fft, FixedSync, Resampler};

use crate::history::{FLOOR_DB, Point, power_to_db};

/// Windows のチャンネル順 (FL FR FC LFE BL BR SL SR) に合わせたチャンネル割り当て。
fn channel_map(channels: usize) -> Vec<Channel> {
    use Channel::*;
    match channels {
        // モノラルは左右両方のスピーカーから鳴る前提で測る。
        1 => vec![DualMono],
        2 => vec![Left, Right],
        4 => vec![Left, Right, LeftSurround, RightSurround],
        6 => vec![Left, Right, Center, Unused, LeftSurround, RightSurround],
        8 => vec![Left, Right, Center, Unused, Mp135, Mm135, Mp090, Mm090],
        n => (0..n)
            .map(|ch| [Left, Right].get(ch).copied().unwrap_or(Unused))
            .collect(),
    }
}

pub struct Meter {
    channels: usize,
    hop_samples: usize,
    pending: Vec<f32>,
    loudness: EbuR128,
    voice: VoiceDetector,
}

impl Meter {
    pub fn new(channels: usize, rate: u32) -> anyhow::Result<Self> {
        let hop_frames = rate as usize / 10;
        let mut loudness = EbuR128::new(channels as u32, rate, Mode::M | Mode::TRUE_PEAK)?;
        loudness.set_channel_map(&channel_map(channels))?;
        Ok(Meter {
            channels,
            hop_samples: hop_frames * channels,
            pending: Vec::new(),
            loudness,
            voice: VoiceDetector::new(hop_frames, rate)?,
        })
    }

    /// インターリーブされたサンプルを追加し、100ms たまるごとに計測結果を返す。
    pub fn push(&mut self, samples: &[f32]) -> anyhow::Result<Vec<Point>> {
        self.pending.extend_from_slice(samples);
        let mut points = Vec::new();
        while self.pending.len() >= self.hop_samples {
            let rest = self.pending.split_off(self.hop_samples);
            let hop = std::mem::replace(&mut self.pending, rest);
            points.push(self.process(&hop)?);
        }
        Ok(points)
    }

    /// 無音を 100ms 分入力する。
    pub fn push_silence(&mut self) -> anyhow::Result<Point> {
        self.pending.clear();
        self.process(&vec![0.0; self.hop_samples])
    }

    fn process(&mut self, hop: &[f32]) -> anyhow::Result<Point> {
        self.loudness.add_frames_f32(hop)?;
        let mut peak = 0f64;
        for ch in 0..self.channels {
            peak = peak.max(self.loudness.prev_true_peak(ch as u32)?);
        }
        Ok(Point::new(
            self.loudness.loudness_window(100)?.max(FLOOR_DB),
            power_to_db(peak * peak),
            self.voice.process(hop, self.channels)?,
        ))
    }
}

/// 16kHz モノラルに落として VAD にかける。
struct VoiceDetector {
    resampler: Fft<f32>,
    detector: Box<earshot::Detector>,
    mono: Vec<f32>,
    resampled: Vec<f32>,
    pending: Vec<f32>,
    score: f32,
}

impl VoiceDetector {
    fn new(hop_frames: usize, rate: u32) -> anyhow::Result<Self> {
        let resampler = Fft::new(
            rate as usize,
            earshot::SAMPLE_RATE,
            hop_frames,
            1,
            FixedSync::Input,
        )?;
        Ok(VoiceDetector {
            resampled: vec![0.0; resampler.output_frames_max()],
            resampler,
            detector: earshot::Detector::default_boxed(),
            mono: Vec::new(),
            pending: Vec::new(),
            score: 0.0,
        })
    }

    /// この 100ms に含まれるフレーム (16ms) のうち最大の音声らしさ。
    fn process(&mut self, hop: &[f32], channels: usize) -> anyhow::Result<f32> {
        // 8ch の仮想デバイスでも実際に鳴るのは 2ch だけのことが多いので、チャンネル数では割らない。
        let gain = if channels == 1 { 1.0 } else { 0.5 };
        self.mono.clear();
        self.mono.extend(
            hop.chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() * gain),
        );

        let frames_out = self.resampled.len();
        let input = InterleavedSlice::new(&self.mono, 1, self.mono.len())?;
        let mut output = InterleavedSlice::new_mut(&mut self.resampled, 1, frames_out)?;
        let (_, written) = self
            .resampler
            .process_into_buffer(&input, &mut output, None)?;
        self.pending.extend_from_slice(&self.resampled[..written]);

        let (frames, _) = self.pending.as_chunks::<{ earshot::FRAME_SIZE }>();
        let used = frames.as_flattened().len();
        if let Some(score) = frames
            .iter()
            .map(|frame| self.detector.predict(&frame[..]).as_f32())
            .reduce(f32::max)
        {
            self.score = score;
        }
        self.pending.drain(..used);
        Ok(self.score)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, Metric, series, stats};

    fn sine(hz: f64, amplitude: f64, rate: u32, channels: usize, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize)
            .flat_map(|i| {
                let x = amplitude * (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin();
                std::iter::repeat_n(x as f32, channels)
            })
            .collect()
    }

    fn measure(samples: &[f32], channels: usize, rate: u32) -> History {
        let mut meter = Meter::new(channels, rate).unwrap();
        let mut history = History::default();
        // 実際のコールバックと同じく、100ms の境界に揃わない塊で入力する。
        for chunk in samples.chunks(480 * channels) {
            for point in meter.push(chunk).unwrap() {
                history.push(history.end().max(1), point);
            }
        }
        history
    }

    /// EBU Tech 3341: ステレオ 1kHz -23dBFS は M / S / I とも -23.0 ±0.1 LUFS。
    #[test]
    fn reference_tone_reads_minus_23_lufs() {
        for rate in [44_100, 48_000, 96_000] {
            let amplitude = 10f64.powf(-23.0 / 20.0);
            let history = measure(&sine(1000.0, amplitude, rate, 2, 10.0), 2, rate);
            let last =
                |metric| series(&history, metric, history.end() - 1, history.end(), 1)[0].unwrap();
            assert!(
                (last(Metric::Momentary) + 23.0).abs() < 0.1,
                "{rate}Hz: {}",
                last(Metric::Momentary)
            );
            assert!((last(Metric::ShortTerm) + 23.0).abs() < 0.1);
            let stats = stats(&history.range(history.first(), history.end()));
            assert!((stats.integrated_lufs.unwrap() + 23.0).abs() < 0.1);
            assert!(
                (stats.max_true_peak_dbtp.unwrap() + 23.0).abs() < 0.3,
                "{stats:?}"
            );
        }
    }

    /// 100ms 刻みから再構成した値が、ebur128 クレートを直接使った値と一致すること。
    #[test]
    fn matches_reference_implementation_on_varying_signal() {
        let rate = 48_000;
        let samples: Vec<f32> = [0.05, 0.4, 0.01, 0.2, 0.1]
            .iter()
            .flat_map(|a| sine(700.0, *a, rate, 2, 12.0))
            .collect();
        let mut reference = EbuR128::new(2, rate, Mode::I | Mode::S | Mode::LRA).unwrap();
        reference.add_frames_f32(&samples).unwrap();
        let history = measure(&samples, 2, rate);
        let ours = stats(&history.range(history.first(), history.end()));
        assert!(
            (ours.integrated_lufs.unwrap() - reference.loudness_global().unwrap()).abs() < 0.05
        );
        let (lra, expected) = (
            ours.loudness_range_lu.unwrap(),
            reference.loudness_range().unwrap(),
        );
        assert!((lra - expected).abs() < 0.2, "{lra} {expected}");
        assert!(
            (history.current(30).unwrap() - reference.loudness_shortterm().unwrap()).abs() < 0.05
        );
    }

    #[test]
    fn mono_input_reads_like_the_same_signal_on_both_speakers() {
        let mono = measure(&sine(1000.0, 0.1, 48_000, 1, 2.0), 1, 48_000);
        let stereo = measure(&sine(1000.0, 0.1, 48_000, 2, 2.0), 2, 48_000);
        assert!((mono.current(4).unwrap() - stereo.current(4).unwrap()).abs() < 0.05);
    }

    #[test]
    fn unusual_formats_are_accepted() {
        for (channels, rate) in [(1, 16_000), (6, 48_000), (8, 192_000), (3, 11_025)] {
            let history = measure(&sine(440.0, 0.1, rate, channels, 1.0), channels, rate);
            assert!(history.current(4).unwrap() > -30.0, "{channels}ch {rate}Hz");
        }
    }

    #[test]
    fn silence_is_recorded_at_the_floor() {
        let mut meter = Meter::new(2, 48_000).unwrap();
        let point = meter.push_silence().unwrap();
        assert_eq!((point.loudness(), point.peak()), (FLOOR_DB, FLOOR_DB));
        assert!(point.voice() < 0.5);
    }
}
