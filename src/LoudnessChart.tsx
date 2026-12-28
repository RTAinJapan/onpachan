import { useEffect, useLayoutEffect, useRef, useState } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { type Chart, type MonitoredDevice, displayName } from "./backend";

const TOP_LUFS = 0;
const BOTTOM_LUFS = -60;
/** これ以下は無音として扱う (BS.1770 の絶対ゲート)。 */
const SILENCE_LUFS = -70;
const TIME_AXIS_HEIGHT = 26;
const PADDING_TOP = 8;
const PADDING_BOTTOM = 6;
/** 見分けのつく色の数。デバイスがこれより多いと、同じ色が 2 台ずつになる。 */
const HUES = 8;
/** 1 台を目立たせている間の、ほかのデバイスの濃さ。 */
const DIMMED = 0.15;

/** 計測していなければ「–」、無音なら「−∞」。 */
export function formatLevel(value: number | null | undefined) {
  if (value == null) return "–";
  return value <= SILENCE_LUFS ? "−∞" : value.toFixed(1).replace("-", "−");
}

interface Props {
  /** このグラフに線を描くデバイス。 */
  devices: MonitoredDevice[];
  /** ツールチップに値を出すデバイス。 */
  allDevices: MonitoredDevice[];
  chart: Chart | undefined;
  /** 右端のメーターに出す現在の Momentary。 */
  levels: Map<string, number | null>;
  /** 目立たせるデバイス。このグラフになければ、どれも同じ濃さで描く。 */
  highlight: string | null;
  timeAxis: boolean;
  /** 狭い場所に置くときの、線と文字を小さくしてカーソルを省いた描き方。 */
  dense: boolean;
}

export function LoudnessChart({ devices, allDevices, chart, levels, highlight, timeAxis, dense }: Props) {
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
  const highlighted = devices.findIndex((d) => d.id === highlight);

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
        focus: { alpha: DIMMED },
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
            values: (_, ticks) => ticks.map((v) => (v === TOP_LUFS || v === BOTTOM_LUFS ? "" : `−${-v}`)),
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

  // グラフを作り直した後も、目立たせている線を引き継ぐ。
  useEffect(() => {
    plot.current?.setSeries(highlighted < 0 ? null : highlighted + 1, { focus: true });
  }, [highlighted, ids, colors, timeAxis, dense, theme]);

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
        {devices.map((device, i) => (
          <div className="meter" key={device.id} style={{ opacity: highlighted < 0 || highlighted === i ? 1 : DIMMED }}>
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

/** 色だけで見分けがつくうちは、デバイス名を繰り返さない。 */
function Tooltip(props: { chart: Chart; index: number; left: number; devices: MonitoredDevice[]; plot: uPlot }) {
  const { chart, index, left, devices, plot } = props;
  const box = useRef<HTMLDivElement>(null);
  const time = new Date(chart.start_ms + index * chart.step_ms);
  const named = devices.length > HUES;

  // 段が低いときや台数が多いときも、ウィンドウからはみ出さない位置に置く。
  useLayoutEffect(() => {
    const { style, offsetWidth, offsetHeight } = box.current!;
    const over = plot.over.getBoundingClientRect();
    const x = over.left + left;
    const place = (wanted: number, room: number) => `${Math.max(Math.min(wanted, room - 8), 8)}px`;
    style.left = place(left > over.width / 2 ? x - 12 - offsetWidth : x + 12, innerWidth - offsetWidth);
    style.top = place(over.top + 4, innerHeight - offsetHeight);
  });

  return (
    <div className={named ? "tooltip named" : "tooltip"} ref={box}>
      <time>{formatTime(time, true)}</time>
      {devices.map((device) => {
        const value = chart.tracks.find((track) => track.id === device.id)?.values[index];
        return (
          <div key={device.id}>
            <span className="line-key" style={{ background: `var(--device-${device.color})` }} />
            {named && <span className="name">{displayName(device, devices)}</span>}
            <strong>{formatLevel(value)}</strong>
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
    return formatTime(new Date(tick * 1000), increment < 60);
  });
}

function formatTime(time: Date, seconds: boolean) {
  const parts = [time.getHours(), time.getMinutes(), ...(seconds ? [time.getSeconds()] : [])];
  return parts.map((n) => String(n).padStart(2, "0")).join(":");
}
