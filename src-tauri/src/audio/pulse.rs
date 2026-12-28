//! PulseAudio からの録音。Windows 以外で開発・動作確認するためのもの。

use std::{
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use cpal::{
    BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use super::{DeviceInfo, DeviceKind};

/// 無音もデータとして届く。
pub const SILENCE_IS_OMITTED: bool = false;

/// これだけデータが途絶えたら、デバイスが使えなくなったとみなす。
const LOST_AFTER: Duration = Duration::from_secs(2);
/// デバイスがまだあるかを確かめる間隔。外されると、録音は黙って別のデバイスへ移される。
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

/// プロセスで 1 つだけ作って使い回す。作るたびにサーバーへの接続が増え、閉じられない。
static HOST: LazyLock<Option<cpal::Host>> =
    LazyLock::new(|| cpal::host_from_id(cpal::HostId::PulseAudio).ok());

fn host() -> anyhow::Result<&'static cpal::Host> {
    HOST.as_ref().context("PulseAudio is not available")
}

fn find(id: &str) -> anyhow::Result<cpal::Device> {
    host()?
        .device_by_id(&id.parse()?)
        .context("device not found")
}

pub fn list_devices() -> anyhow::Result<Vec<DeviceInfo>> {
    let mut devices = Vec::new();
    for device in host()?.devices()? {
        // 再生デバイスで鳴っている音は、対になるモニターソースから録れる。
        let (Ok(id), Ok(description), true) =
            (device.id(), device.description(), device.supports_input())
        else {
            continue;
        };
        let id = id.to_string();
        devices.push(DeviceInfo {
            kind: if id.ends_with(".monitor") {
                DeviceKind::Output
            } else {
                DeviceKind::Input
            },
            name: description.to_string(),
            id,
        });
    }
    Ok(devices)
}

/// 録音中のデバイス。
pub struct Source {
    pub channels: usize,
    pub rate: u32,
    id: String,
    received: rtrb::Consumer<f32>,
    failure: Arc<Mutex<Option<cpal::Error>>>,
    last_received: Instant,
    last_check: Instant,
    _stream: cpal::Stream,
}

impl Source {
    pub fn open(id: &str) -> anyhow::Result<Self> {
        let device = find(id)?;
        let supported = device.default_input_config()?;
        let mut config: StreamConfig = supported.into();
        // 既定だと約 2 秒分がまとめて届き、短くしすぎると取りこぼす。
        config.buffer_size = BufferSize::Fixed(config.sample_rate / 2);
        let (channels, rate) = (config.channels as usize, config.sample_rate);
        let (producer, received) = rtrb::RingBuffer::new(channels * rate as usize * 5);
        let failure = Arc::new(Mutex::new(None));
        let format = supported.sample_format();
        let stream = open_stream(&device, config, format, producer, failure.clone())?;
        stream.play()?;
        Ok(Source {
            channels,
            rate,
            id: id.to_owned(),
            received,
            failure,
            last_received: Instant::now(),
            last_check: Instant::now(),
            _stream: stream,
        })
    }

    /// 前回から届いた分を `samples` に追加する。デバイスが使えなくなっていればエラーになる。
    pub fn read(&mut self, samples: &mut Vec<f32>) -> anyhow::Result<()> {
        if let Some(error) = self.failure.lock().unwrap().take() {
            bail!("{error}");
        }
        let count = self.received.slots();
        if count > 0 {
            samples.extend(self.received.read_chunk(count)?);
            self.last_received = Instant::now();
        } else if self.last_received.elapsed() > LOST_AFTER {
            bail!("no audio data is arriving");
        }
        if self.last_check.elapsed() > CHECK_INTERVAL {
            self.last_check = Instant::now();
            find(&self.id)?;
        }
        Ok(())
    }
}

fn open_stream(
    device: &cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    producer: rtrb::Producer<f32>,
    failure: Arc<Mutex<Option<cpal::Error>>>,
) -> anyhow::Result<cpal::Stream> {
    fn open<T: SizedSample>(
        device: &cpal::Device,
        config: StreamConfig,
        mut producer: rtrb::Producer<f32>,
        failure: Arc<Mutex<Option<cpal::Error>>>,
    ) -> anyhow::Result<cpal::Stream>
    where
        f32: FromSample<T>,
    {
        let on_data = move |data: &[T], _: &cpal::InputCallbackInfo| {
            // 計測側が詰まってあふれた分は捨てる。途中で切るとチャンネルがずれるので塊ごと。
            if let Ok(chunk) = producer.write_chunk_uninit(data.len()) {
                chunk.fill_from_iter(data.iter().map(|x| f32::from_sample_(*x)));
            }
        };
        let on_error = move |error: cpal::Error| match error.kind() {
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {}
            _ => *failure.lock().unwrap() = Some(error),
        };
        Ok(device.build_input_stream(config, on_data, on_error, Some(Duration::from_secs(5)))?)
    }
    match format {
        SampleFormat::F32 => open::<f32>(device, config, producer, failure),
        SampleFormat::F64 => open::<f64>(device, config, producer, failure),
        SampleFormat::I16 => open::<i16>(device, config, producer, failure),
        SampleFormat::I24 => open::<cpal::I24>(device, config, producer, failure),
        SampleFormat::I32 => open::<i32>(device, config, producer, failure),
        SampleFormat::U8 => open::<u8>(device, config, producer, failure),
        other => bail!("unsupported sample format: {other}"),
    }
}
