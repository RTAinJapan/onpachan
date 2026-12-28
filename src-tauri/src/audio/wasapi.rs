//! WASAPI からの録音 (Windows)。
//!
//! cpal の WASAPI 実装は、デバイスの ID を調べるたびに文字列を 1 つ解放し損ねる (0.18.2 で確認)。
//! つなぎ直しやデバイス一覧のために数秒ごとに調べると、つけっぱなしでメモリーが尽きるので、
//! 必要な分だけを直接呼び出している。

use std::{marker::PhantomData, ptr, slice};

use anyhow::{anyhow, bail};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{E_ACCESSDENIED, ERROR_NOT_FOUND},
        Media::{
            Audio::{
                AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
                AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, IAudioCaptureClient,
                IAudioClient, IMMDevice, IMMDeviceEnumerator, IMMEndpoint, MMDeviceEnumerator,
                WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eAll, eCapture,
            },
            KernelStreaming::WAVE_FORMAT_EXTENSIBLE,
            Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT},
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            CoUninitialize, STGM_READ,
        },
    },
    core::{Error, HSTRING, Interface, Result},
};

use super::{DeviceInfo, DeviceKind};

/// 何も再生されていない間は、ループバックのデータ自体が届かない。
pub const SILENCE_IS_OMITTED: bool = true;

/// 取りに行くのが遅れても、これだけの長さは Windows 側にためておける (100ns 単位)。
const BUFFER_DURATION: i64 = 2 * 10_000_000;

/// 作ったスレッドで COM を使えるようにする。COM オブジェクトより後に破棄すること。
struct Com(PhantomData<*const ()>);

impl Com {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Com(PhantomData))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// 呼び出し側で解放する決まりのメモリー。
struct TaskMemory<T>(*mut T);

impl<T> Drop for TaskMemory<T> {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn kind(device: &IMMDevice) -> Result<DeviceKind> {
    let flow = unsafe { device.cast::<IMMEndpoint>()?.GetDataFlow()? };
    Ok(if flow == eCapture {
        DeviceKind::Input
    } else {
        DeviceKind::Output
    })
}

pub fn list_devices() -> anyhow::Result<Vec<DeviceInfo>> {
    let _com = Com::new()?;
    let describe = |device: IMMDevice| unsafe {
        let id = device.GetId()?;
        let _id_memory = TaskMemory(id.0);
        let properties = device.OpenPropertyStore(STGM_READ)?;
        Result::Ok(DeviceInfo {
            id: String::from_utf16_lossy(id.as_wide()),
            name: properties.GetValue(&PKEY_Device_FriendlyName)?.to_string(),
            kind: kind(&device)?,
        })
    };
    let devices = unsafe { enumerator()?.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)? };
    let count = unsafe { devices.GetCount()? };
    // 調べている間に外されたデバイスは飛ばす。
    Ok((0..count)
        .filter_map(|i| describe(unsafe { devices.Item(i) }.ok()?).ok())
        .collect())
}

/// 録音中のデバイス。再生デバイスなら、そこで再生されている音を録る。
pub struct Source {
    pub channels: usize,
    pub rate: u32,
    capture: IAudioCaptureClient,
    _client: IAudioClient,
    _com: Com,
}

impl Source {
    pub fn open(id: &str) -> anyhow::Result<Self> {
        Self::try_open(id).map_err(explain)
    }

    fn try_open(id: &str) -> anyhow::Result<Self> {
        let com = Com::new()?;
        unsafe {
            let device = enumerator()?.GetDevice(&HSTRING::from(id))?;
            let flags = match kind(&device)? {
                DeviceKind::Output => AUDCLNT_STREAMFLAGS_LOOPBACK,
                DeviceKind::Input => 0,
            };
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = TaskMemory(client.GetMixFormat()?);
            if !is_f32(format.0) {
                bail!("unsupported sample format");
            }
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                BUFFER_DURATION,
                0,
                format.0,
                None,
            )?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Source {
                channels: (*format.0).nChannels as usize,
                rate: (*format.0).nSamplesPerSec,
                capture,
                _client: client,
                _com: com,
            })
        }
    }

    /// 前回から届いた分を `samples` に追加する。デバイスが外されたり設定が変わったりするとエラーになる。
    pub fn read(&mut self, samples: &mut Vec<f32>) -> anyhow::Result<()> {
        self.try_read(samples)
            .map_err(|error| explain(error.into()))
    }

    fn try_read(&mut self, samples: &mut Vec<f32>) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (ptr::null_mut(), 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if frames == 0 {
                    break;
                }
                let count = frames as usize * self.channels;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    samples.resize(samples.len() + count, 0.0);
                } else {
                    samples.extend_from_slice(slice::from_raw_parts(data.cast(), count));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

/// Windows が説明文を持たないエラーと、説明文だけでは原因が分からないエラーを言い換える。
fn explain(error: anyhow::Error) -> anyhow::Error {
    let Some(code) = error.downcast_ref::<Error>().map(Error::code) else {
        return error;
    };
    let reason = match code {
        AUDCLNT_E_DEVICE_INVALIDATED => "the device was removed, disabled or reconfigured",
        AUDCLNT_E_DEVICE_IN_USE => "another app is using the device exclusively",
        AUDCLNT_E_SERVICE_NOT_RUNNING => "the Windows Audio service is not running",
        E_ACCESSDENIED => "Windows denied access; check its microphone privacy settings",
        _ if code == ERROR_NOT_FOUND.to_hresult() => "the device is not connected",
        _ => return error,
    };
    anyhow!("{reason} ({code})")
}

/// 共有モードのミキサーは 32bit 浮動小数点で動いているので、実際には必ず真になる。
unsafe fn is_f32(format: *const WAVEFORMATEX) -> bool {
    let basic = unsafe { *format };
    let float = match basic.wFormatTag as u32 {
        WAVE_FORMAT_IEEE_FLOAT => true,
        WAVE_FORMAT_EXTENSIBLE => {
            let format = unsafe { *format.cast::<WAVEFORMATEXTENSIBLE>() }.SubFormat;
            format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        }
        _ => false,
    };
    float && basic.wBitsPerSample == 32
}
