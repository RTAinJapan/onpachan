import type { Live, Metric, MonitoredDevice, Role, Stats } from "./backend";
import { formatLufs } from "./LoudnessChart";
import { type Key, useTranslate } from "./i18n";

interface Props {
  device: MonitoredDevice;
  live: Live | undefined;
  stats: Stats | undefined;
  metric: Metric;
  onRoleChange: (role: Role) => void;
}

const ROLES: Role[] = ["voice", "background", "other"];

/** デバイス 1 台分の見出し。グラフの凡例と、値の一覧を兼ねる。 */
export function DeviceHeader({ device, live, stats, metric, onRoleChange }: Props) {
  const t = useTranslate();
  const figures: [Key, Key, number | null | undefined, string][] = [
    ["integrated", "integratedHint", stats?.integrated_lufs, "LUFS"],
    ["maxMomentary", "maxMomentaryHint", stats?.max_momentary_lufs, "LUFS"],
    ["lra", "lraHint", stats?.loudness_range_lu, "LU"],
    ["truePeak", "truePeakHint", stats?.max_true_peak_dbtp, "dBTP"],
  ];
  return (
    <section className="device" style={{ borderLeftColor: `var(--device-${device.color})` }}>
      <h2 title={device.name}>{device.name}</h2>
      <div className="now">
        <DeviceLevel live={live} metric={metric} />
        <select
          aria-label={t("role")}
          title={t("roleHint")}
          value={device.role}
          onChange={(e) => onRoleChange(e.target.value as Role)}
        >
          {ROLES.map((role) => (
            <option key={role} value={role}>
              {t(role)}
            </option>
          ))}
        </select>
      </div>
      <dl>
        {figures.map(([label, hint, value, unit]) => (
          <div key={label} title={t(hint)}>
            <dt>{t(label)}</dt>
            <dd>{formatLufs(value)}</dd>
            <small>{unit}</small>
          </div>
        ))}
      </dl>
    </section>
  );
}

function DeviceLevel({ live, metric }: { live: Live | undefined; metric: Metric }) {
  const t = useTranslate();
  if (live?.status.state === "unavailable") {
    return (
      <p className="problem" title={live.status.reason}>
        {t("unavailable")}
      </p>
    );
  }
  if (!live || live.status.state === "connecting") return <p className="level muted">{t("connecting")}</p>;
  return (
    <p className="level">
      {formatLufs(live[metric])} <small>LUFS</small>
    </p>
  );
}
