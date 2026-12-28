import { useEffect, useMemo, useState } from "react";
import { type AppState, type Chart, type Config, type ViewSettings, backend } from "./backend";
import { CompactView } from "./CompactView";
import { DeviceDialog, McpDialog } from "./dialogs";
import { DeviceHeader } from "./DeviceHeader";
import { LanguageContext, formatDuration, useTranslate } from "./i18n";
import { LoudnessChart } from "./LoudnessChart";
import { usePoll } from "./usePoll";

const RANGES = [30, 60, 300, 600, 1800, 3600, 3 * 3600, 6 * 3600, 12 * 3600, 24 * 3600];

/** グラフの 1 点が進む間隔に合わせる。長い期間は集計が重いので、頻繁に取り直さない。 */
function chartInterval(rangeSeconds: number) {
  return Math.min(Math.max((rangeSeconds * 1000) / 600, 100), 20_000);
}

export function App() {
  // MCP の待ち受け失敗など、操作と関係なく変わる状態もあるので定期的に取り直す。
  const [revision, setRevision] = useState(0);
  // 本体はこの呼び出しが途絶えると画面が落ちたとみなすので、隠れている間も続ける。
  const state = usePoll(backend.appState, 2000, String(revision), true);
  if (!state) return null;
  return (
    <LanguageContext value={state.config.language}>
      <Monitor state={state} refresh={() => setRevision((n) => n + 1)} />
    </LanguageContext>
  );
}

function Monitor({ state, refresh }: { state: AppState; refresh: () => void }) {
  const { config } = state;
  const { devices, language, range_seconds, metric, compact } = config;
  const ids = devices.map((d) => d.id).join("\n");
  const live = usePoll(backend.live, 100, ids) ?? [];
  const chart = usePoll(backend.chart, chartInterval(range_seconds), `${range_seconds} ${metric} ${ids}`);
  const levels = useMemo(() => new Map(live.map((l) => [l.id, l.momentary])), [live]);

  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);

  const act = async (action: Promise<void>) => {
    await action;
    refresh();
  };
  const toggleCompact = () => void act(backend.setCompact(!compact));

  useEffect(() => {
    const onContextMenu = (e: MouseEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest("input, code")) return; // コピーや貼り付けのメニューを残す。
      e.preventDefault();
      if (!target.closest("dialog")) toggleCompact();
    };
    addEventListener("contextmenu", onContextMenu);
    return () => removeEventListener("contextmenu", onContextMenu);
  }, [compact]);

  if (compact) {
    return <CompactView config={config} chart={chart} live={live} levels={levels} onExit={toggleCompact} />;
  }
  return (
    <FullView
      state={state}
      chart={chart}
      live={live}
      levels={levels}
      act={act}
      onCompact={toggleCompact}
    />
  );
}

interface FullViewProps {
  state: AppState;
  chart: Chart | undefined;
  live: Awaited<ReturnType<typeof backend.live>>;
  levels: Map<string, number | null>;
  act: (action: Promise<void>) => Promise<void>;
  onCompact: () => void;
}

function FullView({ state, chart, live, levels, act, onCompact }: FullViewProps) {
  const t = useTranslate();
  const [dialog, setDialog] = useState<"devices" | "mcp" | null>(null);
  const { config } = state;
  const { devices, layout, metric } = config;

  const setView = (change: Partial<ViewSettings>) => {
    const { language, range_seconds, metric, layout } = config;
    void act(backend.setView({ language, range_seconds, metric, layout, ...change }));
  };
  const lanes = layout === "split" ? devices.map((d) => [d]) : [devices];

  return (
    <div className="app">
      <Toolbar
        config={config}
        mcpFailed={state.mcp_error != null}
        onChange={setView}
        onDevices={() => setDialog("devices")}
        onMcp={() => setDialog("mcp")}
        onCompact={onCompact}
      />
      {state.config_error && (
        <p className="banner problem" title={state.config_error}>
          {t("configError")}
        </p>
      )}
      {devices.length === 0 ? (
        <div className="empty">
          <h1>{t("emptyTitle")}</h1>
          <p>{t("emptyBody")}</p>
          <button onClick={() => setDialog("devices")}>{t("devices")}</button>
        </div>
      ) : (
        <main className={layout}>
          <div className="headers">
            {devices.map((device) => (
              <DeviceHeader
                key={device.id}
                device={device}
                live={live.find((l) => l.id === device.id)}
                stats={chart?.tracks.find((track) => track.id === device.id)?.stats}
                metric={metric}
                onRoleChange={(role) => void act(backend.setRole(device.id, role))}
              />
            ))}
          </div>
          <div className="charts">
            {lanes.map((lane, i) => (
              <LoudnessChart
                key={lane.map((d) => d.id).join()}
                devices={lane}
                allDevices={devices}
                chart={chart}
                levels={levels}
                timeAxis={i === lanes.length - 1}
                dense={false}
              />
            ))}
          </div>
        </main>
      )}
      {dialog === "devices" && (
        <DeviceDialog
          monitored={devices}
          onToggle={(device, monitor) => void act(monitor ? backend.addDevice(device) : backend.removeDevice(device.id))}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog === "mcp" && (
        <McpDialog state={state} onPortChange={(port) => act(backend.setMcpPort(port))} onClose={() => setDialog(null)} />
      )}
    </div>
  );
}

interface ToolbarProps {
  config: Config;
  mcpFailed: boolean;
  onChange: (change: Partial<ViewSettings>) => void;
  onDevices: () => void;
  onMcp: () => void;
  onCompact: () => void;
}

function Toolbar({ config, mcpFailed, onChange, onDevices, onMcp, onCompact }: ToolbarProps) {
  const t = useTranslate();
  const { language, range_seconds, metric, layout } = config;
  // 設定ファイルを手で編集して一覧にない期間にしていても、そのまま選択中として出す。
  const ranges = RANGES.includes(range_seconds) ? RANGES : [...RANGES, range_seconds].sort((a, b) => a - b);
  return (
    <header className="toolbar">
      <label>
        {t("range")}
        <select value={range_seconds} onChange={(e) => onChange({ range_seconds: Number(e.target.value) })}>
          {ranges.map((seconds) => (
            <option key={seconds} value={seconds}>
              {formatDuration(seconds, language)}
            </option>
          ))}
        </select>
      </label>
      <select
        aria-label={t("metric")}
        value={metric}
        onChange={(e) => onChange({ metric: e.target.value as Config["metric"] })}
      >
        <option value="short_term">{t("shortTerm")}</option>
        <option value="momentary">{t("momentary")}</option>
      </select>
      <div className="segmented" role="radiogroup" aria-label={t("layout")}>
        {(["split", "overlay"] as const).map((value) => (
          <label key={value}>
            <input type="radio" name="layout" checked={layout === value} onChange={() => onChange({ layout: value })} />
            {t(value)}
          </label>
        ))}
      </div>
      <span className="spacer" />
      <button onClick={onDevices}>{t("devices")}</button>
      <button onClick={onMcp} className={mcpFailed ? "problem" : undefined}>
        MCP
      </button>
      <button onClick={onCompact} title={t("compactHint")}>
        {t("compact")}
      </button>
      <select
        aria-label={t("language")}
        value={language}
        onChange={(e) => onChange({ language: e.target.value as Config["language"] })}
      >
        <option value="ja">日本語</option>
        <option value="en">English</option>
      </select>
    </header>
  );
}
