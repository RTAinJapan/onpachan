import { useEffect, useRef, useState } from "react";
import {
  type AppState,
  type DeviceInfo,
  type Language,
  type Live,
  MAX_DEVICES,
  MAX_MICS,
  type MonitoredDevice,
  backend,
  splitName,
} from "./backend";
import { Icon, IconButton, Problem, Segmented } from "./controls";
import { Unavailable } from "./Readout";
import { type Key, useTranslate } from "./i18n";
import { usePoll } from "./usePoll";

interface Props {
  state: AppState;
  live: Live[];
  onLanguageChange: (language: Language) => void;
  act: (action: Promise<void>) => Promise<void>;
  onClose: () => void;
}

/** 一度決めたらめったに変えないものを、すべてここに集める。 */
export function Settings({ state, live, onLanguageChange, act, onClose }: Props) {
  const t = useTranslate();
  const { config } = state;
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    ref.current!.showModal();
    ref.current!.focus(); // 先頭のチェックボックスが選ばれた状態で開かないようにする。
  }, []);
  return (
    <dialog
      ref={ref}
      tabIndex={-1}
      aria-label={t("settings")}
      onClose={onClose}
      onClick={(e) => e.target === ref.current && ref.current.close()}
    >
      <div className="settings">
        <header>
          <h1>{t("settings")}</h1>
          <IconButton icon="close" label={t("close")} onClick={() => ref.current!.close()} />
        </header>
        <Devices monitored={config.devices} live={live} language={config.language} act={act} />
        <section className="row">
          <h2>{t("language")}</h2>
          <Segmented
            label={t("language")}
            value={config.language}
            options={[
              { value: "ja", content: "日本語" },
              { value: "en", content: "English" },
            ]}
            onChange={onLanguageChange}
          />
        </section>
        <section className="row">
          <h2>{t("theme")}</h2>
          <Segmented
            label={t("theme")}
            value={config.theme}
            options={[
              { value: "light", content: t("light") },
              { value: "dark", content: t("dark") },
              { value: "device", content: t("device"), title: t("deviceHint") },
            ]}
            onChange={(theme) => void act(backend.setTheme(theme))}
          />
        </section>
        <section className="row">
          <h2>{t("threshold")}</h2>
          <div>
            <NumberInput
              label={t("thresholdHint")}
              value={config.threshold_lufs}
              min={-60}
              max={0}
              step={0.1}
              onChange={(lufs) => void act(backend.setThreshold(lufs))}
            />{" "}
            LUFS
          </div>
        </section>
        <Mcp
          key={config.mcp_port}
          port={config.mcp_port}
          error={state.mcp_error}
          onPortChange={(port) => void act(backend.setMcpPort(port))}
        />
      </div>
    </dialog>
  );
}

const listDevices = () =>
  backend.listDevices().then(
    (devices) => ({ devices, error: null }),
    (error) => ({ devices: [] as DeviceInfo[], error: String(error) }),
  );

interface DevicesProps {
  monitored: MonitoredDevice[];
  live: Live[];
  language: Language;
  act: Props["act"];
}

function Devices({ monitored, live, language, act }: DevicesProps) {
  const t = useTranslate();
  // 開いた時点で選ばれていたものを先頭にまとめる。開いている間は、チェックを変えても行を動かさない。
  const [first] = useState<DeviceInfo[]>(monitored);
  // 開いている間にデバイスがつながることもあるので、一覧は取り直し続ける。
  const list = usePoll(listDevices, 2000, "");
  const has = (devices: DeviceInfo[] | undefined, id: string) => !!devices?.some((d) => d.id === id);

  // 仮想サウンドカードは「1-2」「3-4」…と何台も並ぶので、番号の順にする。
  const order = new Intl.Collator(language, { numeric: true });
  const connected = [...(list?.devices ?? [])].sort((a, b) => order.compare(a.name, b.name));
  const missing = monitored.filter((d) => !has(connected, d.id));
  const rest = [...connected, ...missing]
    .filter((d) => !has(first, d.id))
    .sort((a, b) => order.compare(a.name, b.name));

  const group = (title: Key, devices: DeviceInfo[]) =>
    devices.length > 0 && (
      <section>
        <h2>{t(title)}</h2>
        {devices.map((device) => (
          <Device
            key={device.id}
            device={device}
            monitored={monitored.find((d) => d.id === device.id)}
            connected={connected}
            live={live.find((l) => l.id === device.id)}
            missing={!!list && !has(connected, device.id)}
            full={monitored.length >= MAX_DEVICES}
            act={act}
          />
        ))}
      </section>
    );
  return (
    <div className="devices">
      {list?.error && <Problem icon="warning" detail={`${t("listFailed")}\n${list.error}`} />}
      {group("monitored", first)}
      {list && group("output", rest.filter((d) => d.kind === "output"))}
      {list && group("input", rest.filter((d) => d.kind === "input"))}
    </div>
  );
}

interface DeviceProps {
  device: DeviceInfo;
  monitored: MonitoredDevice | undefined;
  connected: DeviceInfo[];
  live: Live | undefined;
  missing: boolean;
  full: boolean;
  act: Props["act"];
}

/** チェックを入れて追加したその場で、呼び名と、そこに混ざっているマイクも決める。 */
function Device({ device, monitored, connected, live, missing, full, act }: DeviceProps) {
  const t = useTranslate();
  const { id, name, kind } = device;
  const disabled = !monitored && full;
  return (
    <>
      <div className="device">
        <label title={t(disabled ? "deviceLimit" : kind)}>
          <input
            type="checkbox"
            checked={!!monitored}
            disabled={disabled}
            style={monitored && { accentColor: `var(--device-${monitored.color})` }}
            onChange={(e) =>
              void act(e.target.checked ? backend.addDevice({ id, name, kind }) : backend.removeDevice(id))
            }
          />
          <Name name={name} />
          {missing && <Problem icon="unplugged" detail={t("causeRemoved")} />}
        </label>
        {monitored && (
          <>
            <Label value={monitored.label} onChange={(label) => void act(backend.setLabel(id, label))} />
            <MicPicker
              candidates={connected.filter((d) => d.id !== id && !monitored.mics.some((m) => m.id === d.id))}
              full={monitored.mics.length >= MAX_MICS}
              onPick={(mic) => void act(backend.linkMic(id, mic))}
            />
          </>
        )}
      </div>
      {monitored?.mics.map((mic) => {
        const now = live?.mics.find((m) => m.id === mic.id);
        return (
          <div className="device mic" key={mic.id}>
            <div className="mic-name">
              <span className={now?.speaking ? "voice on" : "voice"} title={t(now?.speaking ? "speaking" : "silent")}>
                <Icon name="mic" />
              </span>
              <Name name={mic.name} />
              {now?.status.state === "unavailable" && <Unavailable status={now.status} />}
            </div>
            <Label value={mic.label} onChange={(label) => void act(backend.setMicLabel(id, mic.id, label))} />
            <div className="mic-end">
              <IconButton icon="close" label={t("unlinkMic")} onClick={() => void act(backend.unlinkMic(id, mic.id))} />
            </div>
          </div>
        );
      })}
    </>
  );
}

/** 並べて見比べるのは端子の名前なので、機器の名前は薄くする。 */
function Name({ name }: { name: string }) {
  const [port, unit] = splitName(name);
  return (
    <span className="device-name">
      {port}
      <span className="muted">{unit}</span>
    </span>
  );
}

function Label({ value, onChange }: { value: string; onChange: (label: string) => void }) {
  const t = useTranslate();
  return (
    <input
      type="text"
      aria-label={t("label")}
      title={t("labelHint")}
      placeholder={t("label")}
      defaultValue={value}
      onChange={(e) => onChange(e.target.value)}
    />
  );
}

interface MicPickerProps {
  candidates: DeviceInfo[];
  full: boolean;
  onPick: (mic: DeviceInfo) => void;
}

/** 選ぶとすぐ紐づき、表示は「マイクを足す」のまま変わらない。 */
function MicPicker({ candidates, full, onPick }: MicPickerProps) {
  const t = useTranslate();
  return (
    <select
      className="add-mic"
      aria-label={t("addMic")}
      title={t("addMicHint")}
      value=""
      disabled={full}
      onChange={(e) => onPick(candidates.find((d) => d.id === e.target.value)!)}
    >
      <option value="" hidden>
        {t("addMic")}
      </option>
      {(["input", "output"] as const).map((kind) => {
        const devices = candidates.filter((d) => d.kind === kind);
        return (
          devices.length > 0 && (
            <optgroup key={kind} label={t(kind)}>
              {devices.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </optgroup>
          )
        );
      })}
    </select>
  );
}

interface NumberInputProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
}

/** 入力し終えたときに反映する。範囲外なら元の値に戻す。 */
function NumberInput({ label, value, min, max, step, onChange }: NumberInputProps) {
  return (
    <input
      type="number"
      aria-label={label}
      title={label}
      min={min}
      max={max}
      step={step}
      required
      defaultValue={value}
      onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
      onBlur={({ target }) => {
        if (!target.validity.valid) target.value = String(value);
        else if (target.valueAsNumber !== value) onChange(target.valueAsNumber);
      }}
    />
  );
}

function Mcp({ port, error, onPortChange }: { port: number; error: string | null; onPortChange: (port: number) => void }) {
  const t = useTranslate();
  const url = `http://127.0.0.1:${port}/mcp`;
  return (
    <section className="row">
      <h2>MCP</h2>
      <div className="mcp">
        <code>
          http://127.0.0.1:
          <NumberInput label={t("port")} value={port} min={1024} max={65535} onChange={onPortChange} />
          /mcp
        </code>
        {error && <Problem icon="warning" detail={`${t("mcpFailed")}\n${error}`} />}
        <CopyButton label="URL" text={url} />
        <CopyButton label="Claude Code" text={`claude mcp add --transport http onpachan ${url}`} />
      </div>
    </section>
  );
}

/** 押すと `text` をコピーする。何がコピーされるかはマウスを乗せると出る。 */
function CopyButton({ label, text }: { label: string; text: string }) {
  const t = useTranslate();
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };
  return (
    <button onClick={copy} title={text} aria-label={`${t("copy")}: ${label}`}>
      <Icon name={copied ? "done" : "copy"} />
      {label}
    </button>
  );
}
