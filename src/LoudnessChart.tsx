import { useContext, useEffect, useRef, useState } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import type { Chart, MonitoredDevice } from "./backend";
import { LanguageContext, useTranslate } from "./i18n";

const TOP_LUFS = 0;
const BOTTOM_LUFS = -60;
/** これ以下は無音として扱う (BS.1770 の絶対ゲート)。 */
const SILENCE_LUFS = -70;
const TIME_AXIS_HEIGHT = 26;
const PADDING_TOP = 8;
const PADDING_BOTTOM = 6;

export function formatLufs(value: number | null | undefined) {
  if (value == null) return "–";
  return value <= SILENCE_LUFS ? "-∞" : value.toFixed(1);
}

interface Props {
  /** このグラフに線を描くデバイス。 */
  devices: MonitoredDevice[];
  /** ツールチップに値を出すデバイス。 */
  allDevices: MonitoredDevice[];
  chart: Chart | undefined;
  /** 右端のメーターに出す現在の Momentary。 */
  levels: Map<string, number | null>;
  timeAxis: boolean;
  /** 狭い場所に置くときの、線と文字を小さくしてカーソルを省いた描き方。 */
  dense: boolean;
}

export function LoudnessChart({ devices, allDevices, chart, levels, timeAxis, dense }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot>(null);
  const latest = useRef(chart);
  const [cursor, setCursor] = useState<{ index: number; left: number } | null>(null);
  const [theme, setTheme] = useState(0);

  useEffect(() => {
    const query = matchMedia("(prefers-color-scheme: dark)");
    const changed = () => setTheme((n) => n + 1);
    query.addEventListener("change", changed);
    return () => query.removeEventListener("change", changed);
  }, []);

  const colors = devices.map((d) => d.color).join();
  const ids = devices.map((d) => d.id).join("\n");

  useEffect(() => {
    const element = container.current!;
    const css = getComputedStyle(element);
    const color = (name: string) => css.getPropertyValue(name).trim();
    const axis = {
      stroke: color("--ink-2"),
      font: `${dense ? 10 : 11}px ${css.fontFamily}`,
      grid: { stroke: color("--grid"), width: 1 },
      ticks: { show: false },
    };
    const lineColors = colors.split(",").map((c) => color(`--device-${c}`));
    const instance = new uPlot(
      {
        width: element.clientWidth,
        height: element.clientHeight,
        padding: [PADDING_TOP, 0, timeAxis ? 0 : PADDING_BOTTOM, 0],
        legend: { show: false },
        cursor: dense
          ? { show: false }
          : {
              y: false,
              drag: { x: false, y: false },
              points: { size: 8, width: 2, stroke: color("--surface"), fill: (_, i) => lineColors[i - 1]! },
              sync: { key: "loudness" },
            },
        scales: {
          x: { time: true, range: () => [(latest.current?.start_ms ?? 0) / 1000, (latest.current?.end_ms ?? 1) / 1000] },
          y: { range: [BOTTOM_LUFS, TOP_LUFS] },
        },
        axes: [
          // 目盛りの文字は最後の段だけに出すが、縦の補助線はどの段にも引く。
          { ...axis, size: timeAxis ? TIME_AXIS_HEIGHT : 0, space: 90, values: timeAxis ? formatTicks : () => [] },
          {
            ...axis,
            size: dense ? 26 : 36,
            space: dense ? 16 : 26,
            gap: 4,
            incrs: [5, 10, 20, 30],
            // 両端の数字は上下の段の数字と重なるので省く。
            values: (_, ticks) => ticks.map((v) => (v === TOP_LUFS || v === BOTTOM_LUFS ? "" : String(v))),
          },
        ],
        series: [
          {},
          ...lineColors.map((stroke) => ({
            stroke,
            width: dense ? 1.5 : 2,
            points: { show: false },
          })),
        ],
        hooks: {
          setCursor: [
            (u) => {
              // 同期された他の段ではなく、実際に指している段にだけツールチップを出す。
              const hovering = u.over.matches(":hover");
              setCursor(hovering && u.cursor.idx != null ? { index: u.cursor.idx, left: u.cursor.left! } : null);
            },
          ],
        },
      },
      toPlotData(latest.current, ids),
      element,
    );
    plot.current = instance;
    const observer = new ResizeObserver(() =>
      instance.setSize({ width: element.clientWidth, height: element.clientHeight }),
    );
    observer.observe(element);
    return () => {
      observer.disconnect();
      instance.destroy();
    };
  }, [ids, colors, timeAxis, dense, theme]);

  useEffect(() => {
    latest.current = chart;
    plot.current?.setData(toPlotData(chart, ids));
  }, [chart, ids]);

  return (
    <div className={dense ? "chart dense" : "chart"}>
      <div className="plot" ref={container} />
      <div
        className="meters"
        aria-hidden
        style={{ paddingTop: PADDING_TOP, paddingBottom: timeAxis ? TIME_AXIS_HEIGHT : PADDING_BOTTOM }}
      >
        {devices.map((device) => (
          <div className="meter" key={device.id}>
            <div
              style={{
                height: `${meterHeight(levels.get(device.id))}%`,
                background: `var(--device-${device.color})`,
              }}
            />
          </div>
        ))}
      </div>
      {cursor && chart && (
        <Tooltip chart={chart} index={cursor.index} left={cursor.left} devices={allDevices} plot={plot.current!} />
      )}
    </div>
  );
}

function Tooltip(props: { chart: Chart; index: number; left: number; devices: MonitoredDevice[]; plot: uPlot }) {
  const { chart, index, left, devices, plot } = props;
  const t = useTranslate();
  const language = useContext(LanguageContext);
  const x = plot.over.offsetLeft + left;
  const onRight = left > plot.over.clientWidth / 2;
  const time = new Date(chart.start_ms + index * chart.step_ms);
  return (
    <div
      className="tooltip"
      style={onRight ? { right: `calc(100% - ${x - 12}px)` } : { left: x + 12 }}
    >
      <time>{time.toLocaleTimeString(language, { hour12: false })}</time>
      {devices.map((device) => {
        const value = chart.tracks.find((track) => track.id === device.id)?.values[index];
        return (
          <div key={device.id}>
            <span className="line-key" style={{ background: `var(--device-${device.color})` }} />
            <strong>
              {value == null ? t("noData") : value <= SILENCE_LUFS ? t("silent") : `${value.toFixed(1)} LUFS`}
            </strong>
            <span>{device.name}</span>
          </div>
        );
      })}
    </div>
  );
}

function toPlotData(chart: Chart | undefined, ids: string): uPlot.AlignedData {
  const order = ids.split("\n");
  if (!chart) return [[], ...order.map(() => [])];
  const count = chart.tracks[0]?.values.length ?? 0;
  const times = Array.from({ length: count }, (_, i) => (chart.start_ms + i * chart.step_ms) / 1000);
  return [
    times,
    ...order.map((id) => {
      const values = chart.tracks.find((track) => track.id === id)?.values ?? times.map(() => null);
      // 無音は線を消さず、目盛りの下端に張り付かせて「計測していない」区間と区別する。
      return values.map((v) => (v == null ? null : Math.max(v, BOTTOM_LUFS)));
    }),
  ];
}

function meterHeight(level: number | null | undefined) {
  const ratio = ((level ?? BOTTOM_LUFS) - BOTTOM_LUFS) / (TOP_LUFS - BOTTOM_LUFS);
  return Math.min(Math.max(ratio, 0), 1) * 100;
}

function formatTicks(plot: uPlot, ticks: number[], _axis: number, _space: number, increment: number) {
  return ticks.map((tick) => {
    // 右端に近い目盛りの文字は、はみ出して途中で切れるので出さない。
    if (plot.valToPos(tick, "x") > plot.over.clientWidth - 28) return "";
    const time = new Date(tick * 1000);
    const parts = [time.getHours(), time.getMinutes(), ...(increment < 60 ? [time.getSeconds()] : [])];
    return parts.map((n) => String(n).padStart(2, "0")).join(":");
  });
}
