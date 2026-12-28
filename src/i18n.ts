import { createContext, useContext } from "react";
import type { Language } from "./backend";

const ja = {
  range: "表示期間",
  metric: "指標",
  shortTerm: "Short-term（3秒平均）",
  momentary: "Momentary（0.4秒平均）",
  layout: "グラフの並べ方",
  split: "デバイスごと",
  overlay: "まとめて",
  devices: "デバイスを選ぶ",
  compact: "コンパクト表示",
  compactHint: "グラフだけを枠なしで最前面に表示します。右クリックでも切り替えられます",
  exitCompact: "通常表示に戻す（右クリックでも戻せます）",
  language: "言語",
  close: "閉じる",

  emptyTitle: "監視するデバイスがまだありません",
  emptyBody: "選んだデバイスで再生されている音のラウドネスを、ここにグラフで表示します。仮想デバイスも選べます。",

  outputs: "再生デバイス（再生されている音を測る）",
  inputs: "録音デバイス（入力されている音を測る）",
  noDevices: "見つかりません",
  missing: "現在つながっていないデバイス",
  deviceLimit: "同時に監視できるのは8台までです。",
  listFailed: "デバイスの一覧を取得できません",

  role: "役割",
  roleHint: "声（実況・マイク）と背景音（ゲーム・BGM）のバランスを、MCPで接続したエージェントが調べるときに使います",
  voice: "声",
  background: "背景音",
  other: "分析しない",

  integrated: "期間の平均",
  integratedHint: "Integrated loudness（表示期間・ゲートあり）",
  lra: "強弱の幅",
  lraHint: "Loudness Range",
  maxMomentary: "瞬間最大",
  maxMomentaryHint: "Momentaryの最大値",
  truePeak: "ピーク",
  truePeakHint: "True Peakの最大値",

  connecting: "接続中",
  unavailable: "使えません。自動で再接続を試みています",
  silent: "無音",
  noData: "計測なし",

  mcpBody: "AIエージェントから、計測結果と声のバランス分析を読み取れます。このPCの中からだけ接続できます。",
  mcpRunning: "待ち受け中",
  mcpFailed: "待ち受けできません。ほかのアプリと重ならないポートに変えてください",
  mcpUrl: "接続先",
  mcpClaudeCode: "Claude Codeに追加するコマンド",
  port: "ポート",
  apply: "変更",
  copy: "コピー",
  copied: "コピーしました",

  configError: "設定を保存できません。exeを書き込みできるフォルダーに置いてください",
};

const en: Record<keyof typeof ja, string> = {
  range: "Time range",
  metric: "Measure",
  shortTerm: "Short-term (3 s average)",
  momentary: "Momentary (0.4 s average)",
  layout: "Chart layout",
  split: "Per device",
  overlay: "Combined",
  devices: "Choose devices",
  compact: "Compact view",
  compactHint: "Shows only the charts, frameless and always on top. You can also right-click to switch",
  exitCompact: "Back to full view (or right-click)",
  language: "Language",
  close: "Close",

  emptyTitle: "No devices are being monitored yet",
  emptyBody: "Pick a device to chart the loudness of whatever is playing on it. Virtual devices work too.",

  outputs: "Playback devices (measures what is playing)",
  inputs: "Recording devices (measures the input)",
  noDevices: "None found",
  missing: "Not connected right now",
  deviceLimit: "You can monitor up to 8 devices at once.",
  listFailed: "Can't list audio devices",

  role: "Role",
  roleHint: "Agents connected over MCP use this to compare the voice (commentary, mic) with the background (game, music)",
  voice: "Voice",
  background: "Background",
  other: "Not analyzed",

  integrated: "Range average",
  integratedHint: "Integrated loudness over the displayed range (gated)",
  lra: "Loudness range",
  lraHint: "LRA",
  maxMomentary: "Loudest moment",
  maxMomentaryHint: "Maximum momentary loudness",
  truePeak: "Peak",
  truePeakHint: "Maximum true peak",

  connecting: "Connecting",
  unavailable: "Unavailable. Reconnecting automatically",
  silent: "Silent",
  noData: "Not measured",

  mcpBody: "Lets AI agents read the measurements and the voice balance analysis. Only reachable from this PC.",
  mcpRunning: "Listening",
  mcpFailed: "Can't listen on this port. Pick one that no other app is using",
  mcpUrl: "Address",
  mcpClaudeCode: "Command to add it to Claude Code",
  port: "Port",
  apply: "Change",
  copy: "Copy",
  copied: "Copied",

  configError: "Can't save settings. Put the exe in a folder you can write to",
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
