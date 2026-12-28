import { useEffect, useRef, useState } from "react";
import {
  type AppState,
  type DeviceInfo,
  type DeviceKind,
  type Language,
  MAX_DEVICES,
  type MonitoredDevice,
  type Role,
  backend,
} from "./backend";
import { Icon, IconButton, Problem, Segmented } from "./controls";
import { useTranslate } from "./i18n";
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
        <Devices monitored={config.devices} act={act} />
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
        <Mcp
          key={config.mcp_port}
          port={config.mcp_port}
          error={state.mcp_error}
          onPortChange={(port) => void act(backend.setMcpPort(port))}
        />
        <IconButton icon="close" label={t("close")} className="close" onClick={() => ref.current!.close()} />
      </div>
    </dialog>
  );
}

const listDevices = () =>
  backend.listDevices().then(
    (devices) => ({ devices, error: null }),
    (error) => ({ devices: [] as DeviceInfo[], error: String(error) }),
  );

function Devices({ monitored, act }: { monitored: MonitoredDevice[]; act: Props["act"] }) {
  const t = useTranslate();
  // 開いている間にデバイスがつながることもあるので、一覧は取り直し続ける。
  const list = usePoll(listDevices, 2000, "");
  const full = monitored.length >= MAX_DEVICES;
  const connected = (id: string) => list?.devices.some((d) => d.id === id);

  const group = (kind: DeviceKind) => {
    const missing = monitored.filter((d) => d.kind === kind && !connected(d.id));
    const devices = [...(list?.devices.filter((d) => d.kind === kind) ?? []), ...missing];
    if (devices.length === 0) return null;
    return (
      <section className="devices">
        <h2>{t(kind)}</h2>
        {devices.map((device) => (
          <Device
            key={device.id}
            device={device}
            monitored={monitored.find((d) => d.id === device.id)}
            missing={!!list && !connected(device.id)}
            full={full}
            act={act}
          />
        ))}
      </section>
    );
  };
  return (
    <>
      {list?.error && <Problem icon="warning" detail={`${t("listFailed")}\n${list.error}`} />}
      {group("output")}
      {group("input")}
    </>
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
  const disabled = !monitored && full;
  return (
    <div className="device">
      <label title={disabled ? t("deviceLimit") : undefined}>
        <input
          type="checkbox"
          checked={!!monitored}
          disabled={disabled}
          style={monitored && { accentColor: `var(--device-${monitored.color})` }}
          onChange={(e) =>
            void act(e.target.checked ? backend.addDevice({ id, name, kind }) : backend.removeDevice(id))
          }
        />
        <span>{name}</span>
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
