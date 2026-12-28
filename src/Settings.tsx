import { useEffect, useRef, useState } from "react";
import {
  type AppState,
  type DeviceInfo,
  type Language,
  MAX_DEVICES,
  type MonitoredDevice,
  type Role,
  backend,
  splitName,
} from "./backend";
import { Icon, IconButton, Problem, Segmented } from "./controls";
import { type Key, useTranslate } from "./i18n";
import { usePoll } from "./usePoll";

interface Props {
  state: AppState;
  onLanguageChange: (language: Language) => void;
  act: (action: Promise<void>) => Promise<void>;
  onClose: () => void;
}

/** 一度決めたらめったに変えないものを、すべてここに集める。 */
export function Settings({ state, onLanguageChange, act, onClose }: Props) {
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
        <Devices monitored={config.devices} language={config.language} act={act} />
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

function Devices({ monitored, language, act }: { monitored: MonitoredDevice[]; language: Language; act: Props["act"] }) {
  const t = useTranslate();
  // 開いた時点で選ばれていたものを先頭にまとめる。開いている間は、チェックを変えても行を動かさない。
  const [first] = useState<DeviceInfo[]>(monitored);
  // 開いている間にデバイスがつながることもあるので、一覧は取り直し続ける。
  const list = usePoll(listDevices, 2000, "");
  const has = (devices: DeviceInfo[] | undefined, id: string) => !!devices?.some((d) => d.id === id);

  // 仮想サウンドカードは「1-2」「3-4」…と何台も並ぶので、番号の順にする。
  const order = new Intl.Collator(language, { numeric: true });
  const missing = monitored.filter((d) => !has(list?.devices, d.id));
  const rest = [...(list?.devices ?? []), ...missing]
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
            missing={!!list && !has(list.devices, device.id)}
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
  missing: boolean;
  full: boolean;
  act: Props["act"];
}

const ROLES: Role[] = ["voice", "background", "other"];

/** チェックを入れて追加したその場で、呼び名とバランス分析での役割も決める。 */
function Device({ device, monitored, missing, full, act }: DeviceProps) {
  const t = useTranslate();
  const { id, name, kind } = device;
  // 並べて見比べるのは端子の名前なので、機器の名前は薄くする。
  const [port, unit] = splitName(name);
  const disabled = !monitored && full;
  return (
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
        <span>
          {port}
          <span className="muted">{unit}</span>
        </span>
        {missing && <Problem icon="unplugged" detail={t("causeRemoved")} />}
      </label>
      {monitored && (
        <>
          <input
            type="text"
            aria-label={t("label")}
            title={t("labelHint")}
            placeholder={t("label")}
            defaultValue={monitored.label}
            onChange={(e) => void act(backend.setLabel(id, e.target.value))}
          />
          <Segmented
            label={t("role")}
            value={monitored.role}
            options={ROLES.map((role) => ({ value: role, content: t(role), title: t(`${role}Hint`) }))}
            onChange={(role) => void act(backend.setRole(id, role))}
          />
        </>
      )}
    </div>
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
          <input
            type="number"
            aria-label={t("port")}
            title={t("port")}
            min={1024}
            max={65535}
            required
            defaultValue={port}
            onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
            onBlur={({ target }) => {
              if (!target.validity.valid) target.value = String(port);
              else if (target.valueAsNumber !== port) onPortChange(target.valueAsNumber);
            }}
          />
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
