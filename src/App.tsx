import { useEffect, useMemo, useState } from "react";
import { type AppState, type Chart, type Config, type Live, type ViewSettings, backend, displayName } from "./backend";
import { CompactView } from "./CompactView";
import { Icon, IconButton, Segmented } from "./controls";
import { LanguageContext, formatDuration, useTranslate } from "./i18n";
import { LoudnessChart } from "./LoudnessChart";
import { Readout, describe } from "./Readout";
import { Settings } from "./Settings";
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
      // 「再読み込み」などのメニューは出さない。コピーや貼り付けのメニューは残す。
      if (!target.closest("input, code")) e.preventDefault();
    };
    addEventListener("contextmenu", onContextMenu);
    return () => removeEventListener("contextmenu", onContextMenu);
  }, []);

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
  live: Live[];
  levels: Map<string, number | null>;
  act: (action: Promise<void>) => Promise<void>;
  onCompact: () => void;
}

function FullView({ state, chart, live, levels, act, onCompact }: FullViewProps) {
  const t = useTranslate();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [highlight, setHighlight] = useState<string | null>(null);
  const { config } = state;
  const { devices, layout, metric, threshold_lufs } = config;

  const setView = (change: Partial<ViewSettings>) => {
    const { language, range_seconds, metric, layout } = config;
    void act(backend.setView({ language, range_seconds, metric, layout, ...change }));
  };
  const lanes = layout === "split" ? devices.map((d) => [d]) : [devices];
  // マイクの音量は画面に出さないので、止まっていることはここで知らせる。
  const micProblems = devices.flatMap(({ id, mics }) => {
    const statuses = live.find((l) => l.id === id)?.mics;
    return mics.map((mic) => {
      const status = statuses?.find((s) => s.id === mic.id)?.status;
      return status?.state === "unavailable" && `${displayName(mic, mics)}\n${describe(status, t)}`;
    });
  });
  const problems = [
    state.config_error && `${t("configError")}\n${state.config_error}`,
    state.mcp_error && `${t("mcpFailed")}\n${state.mcp_error}`,
    ...new Set(micProblems),
  ].filter((problem) => typeof problem === "string");

  return (
    <div className="app">
      <Toolbar
        config={config}
        problems={problems}
        onChange={setView}
        onCompact={onCompact}
        onSettings={() => setSettingsOpen(true)}
      />
      {devices.length === 0 ? (
        <button className="first-device" onClick={() => setSettingsOpen(true)}>
          {t("addDevice")}
        </button>
      ) : (
        <main>
          {lanes.map((lane, i) => (
            <section className="lane" key={lane.map((d) => d.id).join()}>
              <LoudnessChart
                devices={lane}
                allDevices={devices}
                chart={chart}
                levels={levels}
                highlight={highlight}
                threshold={threshold_lufs}
                timeAxis={i === lanes.length - 1}
                dense={false}
              />
              <div className="readouts">
                {lane.map((device) => (
                  <Readout
                    key={device.id}
                    device={device}
                    name={displayName(device, devices)}
                    live={live.find((l) => l.id === device.id)}
                    stats={chart?.tracks.find((track) => track.id === device.id)?.stats}
                    metric={metric}
                    threshold={threshold_lufs}
                    onHover={(hovering) => setHighlight(hovering ? device.id : null)}
                  />
                ))}
              </div>
            </section>
          ))}
        </main>
      )}
      {settingsOpen && (
        <Settings
          state={state}
          live={live}
          act={act}
          onLanguageChange={(language) => setView({ language })}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </div>
  );
}

interface ToolbarProps {
  config: Config;
  problems: string[];
  onChange: (change: Partial<ViewSettings>) => void;
  onCompact: () => void;
  onSettings: () => void;
}

/** 運用中に切り替えるものだけを置く。 */
function Toolbar({ config, problems, onChange, onCompact, onSettings }: ToolbarProps) {
  const t = useTranslate();
  const { devices, language, range_seconds, metric, layout } = config;
  // 設定ファイルを手で編集して一覧にない期間にしていても、そのまま選択中として出す。
  const ranges = RANGES.includes(range_seconds) ? RANGES : [...RANGES, range_seconds].sort((a, b) => a - b);
  return (
    <header className="toolbar">
      {devices.length > 0 && (
        <>
          <select
            aria-label={t("range")}
            title={t("range")}
            value={range_seconds}
            onChange={(e) => onChange({ range_seconds: Number(e.target.value) })}
          >
            {ranges.map((seconds) => (
              <option key={seconds} value={seconds}>
                {formatDuration(seconds, language)}
              </option>
            ))}
          </select>
          <Segmented
            label={t("metric")}
            value={metric}
            options={[
              { value: "short_term", content: "S", title: t("shortTerm") },
              { value: "momentary", content: "M", title: t("momentary") },
            ]}
            onChange={(metric) => onChange({ metric })}
          />
          <Segmented
            label={t("layout")}
            value={layout}
            options={[
              { value: "split", content: <Icon name="split" />, title: t("split") },
              { value: "overlay", content: <Icon name="overlay" />, title: t("overlay") },
            ]}
            onChange={(layout) => onChange({ layout })}
          />
        </>
      )}
      <span className="spacer" />
      {problems.length > 0 && (
        <IconButton icon="warning" label={problems.join("\n\n")} className="problem" onClick={onSettings} />
      )}
      <IconButton icon="shrink" label={t("compact")} onClick={onCompact} />
      <IconButton icon="settings" label={t("settings")} onClick={onSettings} />
    </header>
  );
}
