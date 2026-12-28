import { type ReactNode, useEffect, useRef, useState } from "react";
import { type AppState, type DeviceInfo, type DeviceKind, MAX_DEVICES, type MonitoredDevice, backend } from "./backend";
import { useTranslate } from "./i18n";
import { usePoll } from "./usePoll";

function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const t = useTranslate();
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => ref.current!.showModal(), []);
  return (
    <dialog
      ref={ref}
      aria-label={title}
      onClose={onClose}
      onClick={(e) => e.target === ref.current && ref.current.close()}
    >
      <div className="dialog">
        <header>
          <h1>{title}</h1>
          <button onClick={() => ref.current!.close()}>{t("close")}</button>
        </header>
        {children}
      </div>
    </dialog>
  );
}

const listDevices = () =>
  backend.listDevices().then(
    (devices) => ({ devices, error: null }),
    (error) => ({ devices: [] as DeviceInfo[], error: String(error) }),
  );

interface DeviceDialogProps {
  monitored: MonitoredDevice[];
  onToggle: (device: DeviceInfo, monitor: boolean) => void;
  onClose: () => void;
}

export function DeviceDialog({ monitored, onToggle, onClose }: DeviceDialogProps) {
  const t = useTranslate();
  // 開いている間にデバイスがつながることもあるので、一覧は取り直し続ける。
  const list = usePoll(listDevices, 2000, "");
  const full = monitored.length >= MAX_DEVICES;

  const group = (title: string, devices: DeviceInfo[]) => (
    <fieldset>
      <legend>{title}</legend>
      {devices.length === 0 && <p className="muted">{t("noDevices")}</p>}
      {devices.map((device) => {
        const current = monitored.find((d) => d.id === device.id);
        return (
          <label key={device.id}>
            <input
              type="checkbox"
              checked={!!current}
              disabled={!current && full}
              onChange={(e) => onToggle(device, e.target.checked)}
            />
            <span>{device.name}</span>
            {current && <span className="line-key" style={{ background: `var(--device-${current.color})` }} />}
          </label>
        );
      })}
    </fieldset>
  );
  const ofKind = (kind: DeviceKind) => list?.devices.filter((d) => d.kind === kind) ?? [];
  const missing = monitored.filter((d) => !list?.devices.some((found) => found.id === d.id));

  return (
    <Dialog title={t("devices")} onClose={onClose}>
      {full && <p className="note">{t("deviceLimit")}</p>}
      {list?.error && (
        <p className="problem">
          {t("listFailed")}: {list.error}
        </p>
      )}
      {list && missing.length > 0 && group(t("missing"), missing)}
      {list && group(t("outputs"), ofKind("output"))}
      {list && group(t("inputs"), ofKind("input"))}
    </Dialog>
  );
}

interface McpDialogProps {
  state: AppState;
  onPortChange: (port: number) => Promise<void>;
  onClose: () => void;
}

export function McpDialog({ state, onPortChange, onClose }: McpDialogProps) {
  const t = useTranslate();
  const { mcp_port } = state.config;
  const [port, setPort] = useState(String(mcp_port));
  const url = `http://127.0.0.1:${mcp_port}/mcp`;
  return (
    <Dialog title="MCP" onClose={onClose}>
      <p>{t("mcpBody")}</p>
      {state.mcp_error ? (
        <p className="problem" title={state.mcp_error}>
          {t("mcpFailed")}
        </p>
      ) : (
        <>
          <Copyable label={t("mcpUrl")} text={url} />
          <Copyable label={t("mcpClaudeCode")} text={`claude mcp add --transport http onpachan ${url}`} />
        </>
      )}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void onPortChange(Number(port));
        }}
      >
        <label>
          {t("port")}
          <input type="number" min={1024} max={65535} required value={port} onChange={(e) => setPort(e.target.value)} />
        </label>
        <button disabled={Number(port) === mcp_port && !state.mcp_error}>{t("apply")}</button>
      </form>
    </Dialog>
  );
}

function Copyable({ label, text }: { label: string; text: string }) {
  const t = useTranslate();
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1500);
  };
  return (
    <div className="copyable">
      <span>{label}</span>
      <code>{text}</code>
      <button onClick={copy}>{t(copied ? "copied" : "copy")}</button>
    </div>
  );
}
