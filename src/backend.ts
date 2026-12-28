import { invoke } from "@tauri-apps/api/core";

export type Language = "ja" | "en";
/** `device` は OS の設定に合わせる。 */
export type Theme = "light" | "dark" | "device";
export type Metric = "momentary" | "short_term";
export type Layout = "split" | "overlay";
export type Role = "voice" | "background" | "other";
export type DeviceKind = "output" | "input";

export interface DeviceInfo {
  id: string;
  name: string;
  kind: DeviceKind;
}

export interface MonitoredDevice extends DeviceInfo {
  /** ユーザーが付けた名前。付けていなければ空。 */
  label: string;
  role: Role;
  /** 配色の番号 (0 始まり)。 */
  color: number;
}

/** Windows のデバイス名「端子の名前 (機器の名前)」を 2 つに分ける。 */
export function splitName(name: string): [port: string, unit: string] {
  const [, port, unit] = name.match(/^(.+?)( \(.+\))$/) ?? [];
  return port && unit ? [port, unit] : [name, ""];
}

/** 画面に出す名前。付けた名前がなければ、`all` の中で区別がつく限り端子の名前だけにする。 */
export function displayName({ label, name }: MonitoredDevice, all: MonitoredDevice[]) {
  if (label) return label;
  const [port] = splitName(name);
  return all.filter((d) => splitName(d.name)[0] === port).length > 1 ? name : port;
}

export interface ViewSettings {
  language: Language;
  range_seconds: number;
  metric: Metric;
  layout: Layout;
}

export interface Config extends ViewSettings {
  theme: Theme;
  compact: boolean;
  mcp_port: number;
  devices: MonitoredDevice[];
}

export interface AppState {
  config: Config;
  config_error: string | null;
  mcp_error: string | null;
}

export type Status =
  | { state: "connecting" }
  | { state: "running" }
  | { state: "unavailable"; reason: string };

export interface Live {
  id: string;
  status: Status;
  momentary: number | null;
  short_term: number | null;
}

export interface Stats {
  integrated_lufs: number | null;
  loudness_range_lu: number | null;
  max_momentary_lufs: number | null;
  max_short_term_lufs: number | null;
  max_true_peak_dbtp: number | null;
}

export interface Chart {
  start_ms: number;
  step_ms: number;
  end_ms: number;
  tracks: { id: string; values: (number | null)[]; stats: Stats }[];
}

export const MAX_DEVICES = 16;

export const backend = {
  appState: () => invoke<AppState>("app_state"),
  listDevices: () => invoke<DeviceInfo[]>("list_devices"),
  addDevice: (device: DeviceInfo) => invoke<void>("add_device", { device }),
  removeDevice: (id: string) => invoke<void>("remove_device", { id }),
  setRole: (id: string, role: Role) => invoke<void>("set_role", { id, role }),
  setLabel: (id: string, label: string) => invoke<void>("set_label", { id, label }),
  setView: (view: ViewSettings) => invoke<void>("set_view", { view }),
  setTheme: (theme: Theme) => invoke<void>("set_theme", { theme }),
  setMcpPort: (port: number) => invoke<void>("set_mcp_port", { port }),
  setCompact: (compact: boolean) => invoke<void>("set_compact", { compact }),
  live: () => invoke<Live[]>("live"),
  chart: () => invoke<Chart>("chart"),
};
