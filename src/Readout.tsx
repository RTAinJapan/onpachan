import type { Live, Metric, MonitoredDevice, Stats, Status } from "./backend";
import { Problem } from "./controls";
import { formatLevel, isOver } from "./LoudnessChart";
import { type Key, useTranslate } from "./i18n";

interface Props {
  device: MonitoredDevice;
  name: string;
  live: Live | undefined;
  stats: Stats | undefined;
  metric: Metric;
  threshold: number;
  onHover: (hovering: boolean) => void;
}

/** デバイス 1 台分の数値。グラフの右端、いまの音量を指すメーターの隣に置く。 */
export function Readout({ device, name, live, stats, metric, threshold, onHover }: Props) {
  const t = useTranslate();
  // ラウドネスメーターで使われている略称をそのまま出す。
  const figures: [string, Key, number | null | undefined][] = [
    ["I", "integrated", stats?.integrated_lufs],
    ["LRA", "loudnessRange", stats?.loudness_range_lu],
    ["TP", "truePeak", stats?.max_true_peak_dbtp],
  ];
  const [whole, fraction] = formatLevel(live?.[metric]).split(".");
  return (
    <section className="readout" onPointerEnter={() => onHover(true)} onPointerLeave={() => onHover(false)}>
      <h2 title={device.name}>
        <span className="line-key" style={{ background: `var(--device-${device.color})` }} />
        <span>{name}</span>
      </h2>
      <p className={isOver(live?.[metric], threshold) ? "level over" : "level"}>
        {live?.status.state === "unavailable" ? (
          <Unavailable status={live.status} />
        ) : (
          <>
            {whole}
            {fraction && <span>.{fraction}</span>}
          </>
        )}
      </p>
      <dl>
        {figures.map(
          ([label, meaning, value]) =>
            value != null && (
              <div key={label} title={t(meaning)}>
                <dt>{label}</dt>
                <dd>{formatLevel(value)}</dd>
              </div>
            ),
        )}
      </dl>
    </section>
  );
}

/** 本体が返す理由に含まれる、Windows のエラー番号。 */
const CAUSES: [string, Key][] = [
  ["0x88890004", "causeRemoved"],
  ["0x80070490", "causeRemoved"],
  ["0x8889000A", "causeInUse"],
  ["0x88890010", "causeService"],
  ["0x80070005", "causeDenied"],
];

type UnavailableStatus = Extract<Status, { state: "unavailable" }>;

export function describe({ reason }: UnavailableStatus, t: (key: Key) => string) {
  const cause = CAUSES.find(([code]) => reason.includes(code));
  return cause ? t(cause[1]) : reason;
}

export function Unavailable({ status }: { status: UnavailableStatus }) {
  return <Problem icon="unplugged" detail={describe(status, useTranslate())} />;
}
