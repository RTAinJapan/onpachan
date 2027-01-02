import { getCurrentWindow } from "@tauri-apps/api/window";
import { type MouseEvent, useEffect, useState } from "react";
import { type Chart, type Config, type Live, type MonitoredDevice, displayName } from "./backend";
import { IconButton } from "./controls";
import { LoudnessChart, formatLevel, isOver } from "./LoudnessChart";
import { Unavailable } from "./Readout";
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
  const { devices, metric, layout, threshold_lufs } = config;
  const [highlight, setHighlight] = useState<string | null>(null);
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
      {lanes.length === 0 && <p className="muted">{t("noDevices")}</p>}
      {lanes.map((lane, i) => (
        <div className="lane" key={lane.map((d) => d.id).join()}>
          <div className="labels">
            {lane.map((device) => (
              <Label
                key={device.id}
                device={device}
                name={displayName(device, devices)}
                live={live.find((l) => l.id === device.id)}
                metric={metric}
                threshold={threshold_lufs}
                onHover={(hovering) => setHighlight(hovering ? device.id : null)}
              />
            ))}
          </div>
          <LoudnessChart
            devices={lane}
            allDevices={devices}
            chart={chart}
            levels={levels}
            highlight={highlight}
            threshold={threshold_lufs}
            timeAxis={!dense && i === lanes.length - 1}
            dense={dense}
          />
        </div>
      ))}
      <IconButton icon="expand" label={t("exitCompact")} className="exit" onClick={onExit} />
    </div>
  );
}

interface LabelProps {
  device: MonitoredDevice;
  name: string;
  live: Live | undefined;
  metric: Config["metric"];
  threshold: number;
  onHover: (hovering: boolean) => void;
}

function Label({ device, name, live, metric, threshold, onHover }: LabelProps) {
  return (
    <span className="label" onPointerEnter={() => onHover(true)} onPointerLeave={() => onHover(false)}>
      <span className="line-key" style={{ background: `var(--device-${device.color})` }} />
      <span className="name">{name}</span>
      {live?.status.state === "unavailable" ? (
        <Unavailable status={live.status} />
      ) : (
        <strong className={isOver(live?.[metric], threshold) ? "over" : undefined}>{formatLevel(live?.[metric])}</strong>
      )}
    </span>
  );
}
