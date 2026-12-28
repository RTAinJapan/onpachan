import { invoke } from "@tauri-apps/api/core";

export type Language = "ja" | "en";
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

export const displayName = (device: MonitoredDevice) => device.label || device.name;

export interface ViewSettings {
  language: Language;
  range_seconds: number;
  metric: Metric;
  layout: Layout;
}

export interface Config extends ViewSettings {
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

export const MAX_DEVICES = 8;

export const backend = {
  appState: () => invoke<AppState>("app_state"),
  listDevices: () => invoke<DeviceInfo[]>("list_devices"),
  addDevice: (device: DeviceInfo) => invoke<void>("add_device", { device }),
  removeDevice: (id: string) => invoke<void>("remove_device", { id }),
  setRole: (id: string, role: Role) => invoke<void>("set_role", { id, role }),
  setLabel: (id: string, label: string) => invoke<void>("set_label", { id, label }),
  setView: (view: ViewSettings) => invoke<void>("set_view", { view }),
  setMcpPort: (port: number) => invoke<void>("set_mcp_port", { port }),
  setCompact: (compact: boolean) => invoke<void>("set_compact", { compact }),
  live: () => invoke<Live[]>("live"),
  chart: () => invoke<Chart>("chart"),
};
