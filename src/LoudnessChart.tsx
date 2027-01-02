import { useEffect, useLayoutEffect, useRef, useState } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { type Chart, type MonitoredDevice, displayName } from "./backend";

const TOP_LUFS = 0;
const BOTTOM_LUFS = -60;
/** これ以下は無音として扱う (BS.1770 の絶対ゲート)。 */
const SILENCE_LUFS = -70;
/** 音量の目盛り。狭くて並べきれないときは、先にあるものを優先する。 */
const LEVEL_TICKS = [-18, -36, -54, -9, -27, -45, -6, -3];
const TIME_AXIS_HEIGHT = 26;
const AXIS_GAP = 4;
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

/** しきい値を超えているか。 */
export function isOver(value: number | null | undefined, threshold: number) {
  return value != null && value > threshold;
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
  /** これを超えた部分を赤く示す (LUFS)。 */
  threshold: number;
  timeAxis: boolean;
  /** 狭い場所に置くときの、線と文字を小さくしてカーソルを省いた描き方。 */
  dense: boolean;
}

export function LoudnessChart(props: Props) {
  const { devices, allDevices, chart, levels, highlight, threshold, timeAxis, dense } = props;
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
    const over = color("--over");
    const fontSize = dense ? 10 : 11;
    const axis = {
      stroke: color("--ink-2"),
      font: `${fontSize}px ${css.fontFamily}`,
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
            size: dense ? 34 : 40,
            gap: AXIS_GAP,
            // 目盛りは splits で決める。uPlot の自動の間隔は、高さによらず目盛りを出させるためだけに渡す。
            space: 1,
            incrs: [TOP_LUFS - BOTTOM_LUFS],
            splits: (u) => levelTicks(u.over.clientHeight, fontSize + 3, threshold),
            values: (_, ticks) => ticks.map((v) => `−${-v}`),
          },
        ],
        series: [
          {},
          ...lineColors.map((stroke) => ({
            // 重ねているときは線の色でデバイスを見分けるので、線は変えずに、超えた部分の塗りだけを赤くする。
            stroke: lineColors.length > 1 ? stroke : (u: uPlot) => splitColor(u, threshold, over, stroke),
            fill: (u: uPlot) =>
              lineColors.length > 1
                ? splitColor(u, threshold, `${over}38`, `${over}00`)
                : splitColor(u, threshold, `${over}50`, `${stroke}28`),
            fillTo: BOTTOM_LUFS,
            width: dense ? 1.5 : 2,
            points: { show: false },
          })),
        ],
        hooks: {
          draw: [(u) => drawThreshold(u, threshold, over, `${fontSize * devicePixelRatio}px ${css.fontFamily}`)],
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
  }, [ids, colors, threshold, timeAxis, dense, theme]);

  // グラフを作り直した後も、目立たせている線を引き継ぐ。
  useEffect(() => {
    plot.current?.setSeries(highlighted < 0 ? null : highlighted + 1, { focus: true });
  }, [highlighted, ids, colors, threshold, timeAxis, dense, theme]);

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
                clipPath: `inset(${fromTop(levels.get(device.id) ?? BOTTOM_LUFS) * 100}% 0 0)`,
                background: `linear-gradient(var(--over) ${fromTop(threshold) * 100}%, var(--device-${device.color}) 0)`,
              }}
            />
          </div>
        ))}
      </div>
      {cursor && chart && (
        <Tooltip
          chart={chart}
          index={cursor.index}
          left={cursor.left}
          devices={allDevices}
          threshold={threshold}
          plot={plot.current!}
        />
      )}
    </div>
  );
}

/** 色だけで見分けがつくうちは、デバイス名を繰り返さない。 */
function Tooltip(props: {
  chart: Chart;
  index: number;
  left: number;
  devices: MonitoredDevice[];
  threshold: number;
  plot: uPlot;
}) {
  const { chart, index, left, devices, threshold, plot } = props;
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
            <strong className={isOver(value, threshold) ? "over" : undefined}>{formatLevel(value)}</strong>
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

/** 目盛りの上端を 0、下端を 1 とした位置。 */
function fromTop(level: number) {
  return Math.min(Math.max((TOP_LUFS - level) / (TOP_LUFS - BOTTOM_LUFS), 0), 1);
}

/** 文字が重ならない目盛り。しきい値の数字は `drawThreshold` が描くので、その場所は空けておく。 */
function levelTicks(height: number, minGap: number, threshold: number) {
  const ticks: number[] = [];
  for (const tick of LEVEL_TICKS) {
    const fits = [threshold, ...ticks].every((t) => Math.abs(fromTop(t) - fromTop(tick)) * height >= minGap);
    if (fits) ticks.push(tick);
  }
  return ticks.sort((a, b) => a - b);
}

/** しきい値を境に、上と下で色を変える。 */
function splitColor(plot: uPlot, threshold: number, above: string, below: string) {
  const { top, height } = plot.bbox;
  const gradient = plot.ctx.createLinearGradient(0, top, 0, top + height);
  gradient.addColorStop(fromTop(threshold), above);
  gradient.addColorStop(fromTop(threshold), below);
  return gradient;
}

/** しきい値の線と数字。 */
function drawThreshold({ ctx, bbox }: uPlot, threshold: number, color: string, font: string) {
  const y = bbox.top + fromTop(threshold) * bbox.height;
  ctx.save();
  ctx.strokeStyle = ctx.fillStyle = color;
  ctx.lineWidth = devicePixelRatio;
  ctx.setLineDash([4 * devicePixelRatio, 4 * devicePixelRatio]);
  ctx.beginPath();
  ctx.moveTo(bbox.left, y);
  ctx.lineTo(bbox.left + bbox.width, y);
  ctx.stroke();
  ctx.font = font;
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  ctx.fillText(String(threshold).replace("-", "−"), bbox.left - AXIS_GAP * devicePixelRatio, y);
  ctx.restore();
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
