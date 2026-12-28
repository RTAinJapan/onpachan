import { getCurrentWindow } from "@tauri-apps/api/window";
import { type MouseEvent, useEffect, useState } from "react";
import type { Chart, Config, Live, MonitoredDevice } from "./backend";
import { LoudnessChart, formatLufs } from "./LoudnessChart";
import { useTranslate } from "./i18n";

interface Props {
  config: Config;
  chart: Chart | undefined;
  live: Live[];
  levels: Map<string, number | null>;
  onExit: () => void;
}

/** 1 段あたりの高さか幅がこれより小さければ、詰めた描き方にする。 */
const DENSE_HEIGHT = 130;
const DENSE_WIDTH = 420;

/** グラフと現在値だけの表示。どこをつかんでも動かせる。 */
export function CompactView({ config, chart, live, levels, onExit }: Props) {
  const t = useTranslate();
  const { devices, metric, layout } = config;
  const [size, setSize] = useState({ width: innerWidth, height: innerHeight });

  useEffect(() => {
    const onResize = () => setSize({ width: innerWidth, height: innerHeight });
    addEventListener("resize", onResize);
    return () => removeEventListener("resize", onResize);
  }, []);

  const onMouseDown = (e: MouseEvent) => {
    const onButton = (e.target as HTMLElement).closest("button");
    if (e.button === 0 && !onButton) void getCurrentWindow().startDragging();
  };

  const lanes = layout === "split" ? devices.map((d) => [d]) : devices.length > 0 ? [devices] : [];
  const dense = size.height / lanes.length < DENSE_HEIGHT || size.width < DENSE_WIDTH;
  return (
    <div className={dense ? "compact dense" : "compact"} onMouseDown={onMouseDown}>
      {lanes.length === 0 && <p className="muted">{t("emptyTitle")}</p>}
      {lanes.map((lane, i) => (
        <div className="lane" key={lane.map((d) => d.id).join()}>
          <div className="labels">
            {lane.map((device) => (
              <Label key={device.id} device={device} live={live.find((l) => l.id === device.id)} metric={metric} />
            ))}
          </div>
          <LoudnessChart
            devices={lane}
            allDevices={devices}
            chart={chart}
            levels={levels}
            timeAxis={!dense && i === lanes.length - 1}
            dense={dense}
          />
        </div>
      ))}
      <button className="exit" onClick={onExit} title={t("exitCompact")} aria-label={t("exitCompact")}>
        <svg viewBox="0 0 16 16" aria-hidden>
          <path d="M9.5 2.5h4v4M13 3 9 7M6.5 13.5h-4v-4M3 13l4-4" />
        </svg>
      </button>
    </div>
  );
}

function Label({ device, live, metric }: { device: MonitoredDevice; live: Live | undefined; metric: Config["metric"] }) {
  const t = useTranslate();
  const unavailable = live?.status.state === "unavailable";
  return (
    <span className="label">
      <span className="line-key" style={{ background: `var(--device-${device.color})` }} />
      <span className="name">{device.name}</span>
      {unavailable ? <span className="problem">{t("noData")}</span> : <strong>{formatLufs(live?.[metric])}</strong>}
    </span>
  );
}
