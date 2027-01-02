//! 実行ファイルの横に置く設定ファイル (`config.json`)。

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{audio::DeviceKind, history::Metric};

/// 同時に監視できる数。
pub const MAX_DEVICES: usize = 16;
/// 1 台に紐づけられるマイクの数。
pub const MAX_MICS: usize = 16;
/// 見分けのつく色の数。配色番号がこれだけ離れたデバイスは同じ色になる (`style.css` の `--device-*`)。
const HUES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Ja,
    En,
}

impl Language {
    fn from_os() -> Self {
        Self::from_locale(&sys_locale::get_locale().unwrap_or_default())
    }

    fn from_locale(locale: &str) -> Self {
        let primary = locale.split(['-', '_', '.']).next().unwrap_or_default();
        if primary.eq_ignore_ascii_case("ja") {
            Language::Ja
        } else {
            Language::En
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    Dark,
    /// OS の設定に合わせる。
    #[default]
    Device,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    /// デバイスごとに 1 段ずつ。
    Split,
    /// 1 つのグラフに重ねる。
    Overlay,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct DeviceConfig {
    pub id: String,
    /// OS でのデバイス名。
    pub name: String,
    /// ユーザーが付けた名前。付けていなければ空。
    #[serde(default)]
    pub label: String,
    pub kind: DeviceKind,
    /// 配色の番号 (0 始まり)。デバイスを増減しても他のデバイスの色が変わらないように保存する。
    pub color: usize,
    /// この音に混ざっている声の、混ぜる前のチャンネル。
    #[serde(default)]
    pub mics: Vec<MicConfig>,
}

/// その人が喋っている時間を知るためだけに計測するデバイス。画面には音量を出さない。
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MicConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub label: String,
    pub kind: DeviceKind,
}

fn display_name<'a>(label: &'a str, name: &'a str) -> &'a str {
    if label.is_empty() { name } else { label }
}

impl DeviceConfig {
    pub fn display_name(&self) -> &str {
        display_name(&self.label, &self.name)
    }

    /// `key` がこのデバイスの ID か、付けた名前か、OS でのデバイス名か。
    pub fn is_called(&self, key: &str) -> bool {
        self.id == key || self.display_name() == key || self.name == key
    }
}

impl MicConfig {
    pub fn display_name(&self) -> &str {
        display_name(&self.label, &self.name)
    }
}

/// 位置は枠を含む左上、大きさは枠を除いた内側。どちらも物理ピクセル。
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    pub theme: Theme,
    /// グラフの表示期間 (秒)。
    pub range_seconds: u32,
    pub metric: Metric,
    pub layout: Layout,
    /// これを超えた音量を、画面で赤く示す (LUFS)。
    pub threshold_lufs: f64,
    pub compact: bool,
    pub window: Option<Bounds>,
    pub compact_window: Option<Bounds>,
    pub mcp_port: u16,
    pub devices: Vec<DeviceConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            language: Language::from_os(),
            theme: Theme::default(),
            range_seconds: 300,
            metric: Metric::ShortTerm,
            layout: Layout::Split,
            threshold_lufs: -23.0,
            compact: false,
            window: None,
            compact_window: None,
            mcp_port: 47108,
            devices: Vec::new(),
        }
    }
}

impl Config {
    /// 手で編集された値も含めて、扱える範囲に直す。
    fn sanitize(&mut self) {
        self.range_seconds = self.range_seconds.clamp(10, 24 * 60 * 60);
        // グラフの目盛りの範囲。
        self.threshold_lufs = self.threshold_lufs.clamp(-60.0, 0.0);
        self.devices.truncate(MAX_DEVICES);
        for i in 0..self.devices.len() {
            let (before, rest) = self.devices.split_at_mut(i);
            let color = &mut rest[0].color;
            if *color >= MAX_DEVICES || before.iter().any(|d| d.color == *color) {
                *color = free_color(before);
            }
            rest[0].mics.truncate(MAX_MICS);
        }
    }

    /// 計測が必要なデバイスの ID。重複することがある。
    pub fn captured_ids(&self) -> impl Iterator<Item = &String> {
        self.devices
            .iter()
            .flat_map(|d| std::iter::once(&d.id).chain(d.mics.iter().map(|m| &m.id)))
    }
}

/// 使われていない配色番号。まだ誰も使っていない色があれば、それを優先する。
/// `devices` は `MAX_DEVICES` 未満であること。
pub fn free_color(devices: &[DeviceConfig]) -> usize {
    (0..MAX_DEVICES)
        .filter(|c| devices.iter().all(|d| d.color != *c))
        .min_by_key(|c| {
            devices
                .iter()
                .filter(|d| d.color % HUES == c % HUES)
                .count()
        })
        .unwrap_or(0)
}

pub fn default_path() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("config.json"))
}

/// 設定を読む。無ければ既定値で作成する。壊れていれば `config.broken.json` に退避して作り直す。
/// 2 つ目の戻り値はファイルに書き込めたかどうか。書けなくても、読めた設定はそのまま使う。
pub fn load(path: &Path) -> (Config, io::Result<()>) {
    let (mut config, readable) = match read(path) {
        Ok(config) => (config, Ok(())),
        Err(error) => (Config::default(), Err(error)),
    };
    config.sanitize();
    let written = readable.and_then(|()| save(path, &config));
    (config, written)
}

fn read(path: &Path) -> io::Result<Config> {
    let text = match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        text => text?,
    };
    // メモ帳などで保存すると先頭に BOM が付くことがある。
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(config) => Ok(config),
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            fs::rename(path, path.with_extension("broken.json"))?;
            Ok(Config::default())
        }
    }
}

/// 書き込み中に落ちても壊れたファイルが残らないよう、別名で書いてから置き換える。
pub fn save(path: &Path, config: &Config) -> io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_string_pretty(config)? + "\n")?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("onpachan-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("config.json")
    }

    #[test]
    fn language_follows_the_os_locale() {
        for (locale, expected) in [
            ("ja-JP", Language::Ja),
            ("ja", Language::Ja),
            ("ja_JP.UTF-8", Language::Ja),
            ("en-US", Language::En),
            ("zh-Hant-TW", Language::En),
            ("jam", Language::En),
            ("", Language::En),
        ] {
            assert_eq!(Language::from_locale(locale), expected, "{locale}");
        }
    }

    #[test]
    fn first_launch_creates_the_file_and_later_launches_keep_it() {
        let path = temp_path("first");
        let (mut config, written) = load(&path);
        written.unwrap();
        let file: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            file["language"],
            serde_json::to_value(config.language).unwrap()
        );
        assert_eq!(file["range_seconds"], 300);
        assert_eq!(file["theme"], "device");

        config.language = if config.language == Language::Ja {
            Language::En
        } else {
            Language::Ja
        };
        config.theme = Theme::Dark;
        config.compact = true;
        save(&path, &config).unwrap();
        assert_eq!(load(&path).0, config);
    }

    #[test]
    fn devices_go_by_their_given_name_and_keep_the_original() {
        let json = r#"{"id":"a","name":"CABLE Input","kind":"output","color":0}"#;
        let mut device: DeviceConfig = serde_json::from_str(json).unwrap();
        assert_eq!(device.display_name(), "CABLE Input");
        assert!(!device.is_called(""));

        device.label = "実況".into();
        assert_eq!(device.display_name(), "実況");
        for key in ["a", "実況", "CABLE Input"] {
            assert!(device.is_called(key), "{key}");
        }
        assert!(!device.is_called("ゲーム"));
    }

    #[test]
    fn partial_and_out_of_range_files_are_repaired() {
        let path = temp_path("partial");
        // role は、役割をデバイスごとに選んでいた頃のもの。
        let device = r#"{"id":"a","name":"A","kind":"output","role":"background","color":3}"#;
        fs::write(
            &path,
            format!("\u{feff}{{\"language\":\"en\",\"range_seconds\":0,\"threshold_lufs\":5,\"devices\":[{device},{device}]}}"),
        )
        .unwrap();
        let config = load(&path).0;
        assert_eq!((config.language, config.range_seconds), (Language::En, 10));
        assert_eq!(config.threshold_lufs, 0.0);
        assert_eq!(
            config.devices.iter().map(|d| d.color).collect::<Vec<_>>(),
            [3, 0]
        );
    }

    #[test]
    fn colors_repeat_only_after_all_of_them_are_used() {
        let device = |color| DeviceConfig {
            color,
            ..serde_json::from_str(r#"{"id":"a","name":"A","kind":"output","color":0}"#).unwrap()
        };
        let mut devices: Vec<DeviceConfig> = Vec::new();
        for _ in 0..MAX_DEVICES {
            devices.push(device(free_color(&devices)));
        }
        let colors: Vec<_> = devices.iter().map(|d| d.color).collect();
        assert_eq!(colors, (0..MAX_DEVICES).collect::<Vec<_>>());

        // 9 は 1 と同じ色なので、1 が空いていても 2 を選ぶ。
        assert_eq!(free_color(&[device(0), device(9)]), 2);
    }

    #[test]
    fn broken_files_are_kept_aside() {
        let path = temp_path("broken");
        fs::write(&path, "{ oops").unwrap();
        assert!(load(&path).0.devices.is_empty());
        assert_eq!(
            fs::read_to_string(path.with_file_name("config.broken.json")).unwrap(),
            "{ oops"
        );
    }

    #[test]
    fn existing_settings_are_used_even_if_the_folder_is_read_only() {
        let path = temp_path("readonly");
        fs::write(&path, r#"{"range_seconds":60}"#).unwrap();
        // 一時ファイルの場所をふさいで、書き込みを失敗させる。
        fs::create_dir(path.with_extension("json.tmp")).unwrap();
        let (config, written) = load(&path);
        assert_eq!(config.range_seconds, 60);
        assert_eq!(config.threshold_lufs, -23.0);
        assert!(written.is_err());
    }
}
