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
  compact: "コンパクト表示（右クリック）",
  exitCompact: "通常表示に戻す（右クリック）",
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
  role: "バランス分析での役割",
  voice: "声",
  voiceHint: "背景音に埋もれていないかを調べる",
  background: "背景音",
  backgroundHint: "声とのバランスを調べる",
  other: "分析しない",
  otherHint: "音量だけを測る",

  language: "言語",
  theme: "テーマ",
  light: "ライト",
  dark: "ダーク",
  device: "デバイス",
  deviceHint: "OSの設定に合わせる",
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
  compact: "Compact view (right-click)",
  exitCompact: "Back to full view (right-click)",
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
  role: "Role in the balance analysis",
  voice: "Voice",
  voiceHint: "Checked for being buried by the background",
  background: "Background",
  backgroundHint: "Compared with the voice",
  other: "Don't analyze",
  otherHint: "Only measured",

  language: "Language",
  theme: "Theme",
  light: "Light",
  dark: "Dark",
  device: "Device",
  deviceHint: "Follow the OS setting",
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
