import { createContext, useContext } from "react";
import type { Language } from "./backend";

const ja = {
  range: "表示期間",
  metric: "線と数字に出す値",
  shortTerm: "Short-term（3秒）",
  momentary: "Momentary（0.4秒）",
  layout: "グラフの並べ方",
  split: "デバイスごと",
  overlay: "重ねる",
  compact: "コンパクト表示",
  exitCompact: "通常表示に戻す",
  settings: "設定",
  close: "閉じる",

  integrated: "Integrated: 表示期間の平均 (LUFS)",
  loudnessRange: "Loudness Range: 表示期間の強弱の幅 (LU)",
  truePeak: "True Peak: 表示期間の最大 (dBTP)",

  addDevice: "デバイスを追加",
  noDevices: "デバイスがありません",
  deviceLimit: "監視できるのは16台までです",
  monitored: "監視中",
  output: "再生デバイス",
  input: "録音デバイス",

  label: "名前",
  labelHint: "画面とMCPで使う名前。空ならデバイス名のまま",
  addMic: "マイクを足す",
  addMicHint: "この音に混ざっている声のマイク。喋っている間に音量が上がるかを、MCPで調べられます",
  unlinkMic: "マイクを外す",
  speaking: "声を検出しています",
  silent: "声は検出していません",

  language: "言語",
  theme: "テーマ",
  light: "ライト",
  dark: "ダーク",
  device: "デバイス",
  deviceHint: "OSの設定に合わせる",
  threshold: "しきい値",
  thresholdHint: "これを超えた音量を赤く示す (LUFS)",
  port: "ポート",
  copy: "コピー",

  causeRemoved: "つながっていません。つながれば自動で再開します",
  causeInUse: "ほかのアプリが占有しています。空けば自動で再開します",
  causeService: "WindowsのAudioサービスが止まっています",
  causeDenied: "Windowsのマイクのプライバシー設定で止められています",
  listFailed: "デバイスの一覧を取得できません",
  configError: "設定を保存できません。exeを書き込みできるフォルダーに置いてください",
  mcpFailed: "MCPのポートをほかのアプリが使っています。空くまで待つか、番号を変えてください",
};

const en: Record<keyof typeof ja, string> = {
  range: "Time range",
  metric: "Value shown by the lines and numbers",
  shortTerm: "Short-term (3 s)",
  momentary: "Momentary (0.4 s)",
  layout: "Chart layout",
  split: "One chart per device",
  overlay: "All in one chart",
  compact: "Compact view",
  exitCompact: "Back to full view",
  settings: "Settings",
  close: "Close",

  integrated: "Integrated: average over the time range (LUFS)",
  loudnessRange: "Loudness range over the time range (LU)",
  truePeak: "True peak: highest in the time range (dBTP)",

  addDevice: "Add devices",
  noDevices: "No devices",
  deviceLimit: "You can monitor up to 16 devices",
  monitored: "Monitored",
  output: "Playback devices",
  input: "Recording devices",

  label: "Name",
  labelHint: "Used on screen and over MCP. Leave empty to use the device name",
  addMic: "Add mic",
  addMicHint: "A microphone that is part of this sound. MCP can then check whether the level rises while it speaks",
  unlinkMic: "Remove mic",
  speaking: "Voice detected",
  silent: "No voice detected",

  language: "Language",
  theme: "Theme",
  light: "Light",
  dark: "Dark",
  device: "Device",
  deviceHint: "Follow the OS setting",
  threshold: "Threshold",
  thresholdHint: "Levels above this are shown in red (LUFS)",
  port: "Port",
  copy: "Copy",

  causeRemoved: "Not connected. Resumes automatically once it is back",
  causeInUse: "Another app has exclusive use of it. Resumes automatically once it is free",
  causeService: "The Windows Audio service is stopped",
  causeDenied: "Blocked by the Windows microphone privacy settings",
  listFailed: "Can't list audio devices",
  configError: "Can't save settings. Put the exe in a folder you can write to",
  mcpFailed: "Another app is using the MCP port. Wait until it is free, or change the number",
};

const messages = { ja, en };

export type Key = keyof typeof ja;

export const LanguageContext = createContext<Language>("en");

export function useTranslate() {
  const language = useContext(LanguageContext);
  return (key: Key) => messages[language][key];
}

const UNITS = {
  ja: { second: "秒", minute: "分", hour: "時間" },
  en: { second: " s", minute: " min", hour: " h" },
};

export function formatDuration(seconds: number, language: Language) {
  const units = UNITS[language];
  if (seconds % 3600 === 0) return `${seconds / 3600}${units.hour}`;
  if (seconds % 60 === 0) return `${seconds / 60}${units.minute}`;
  return `${seconds}${units.second}`;
}
