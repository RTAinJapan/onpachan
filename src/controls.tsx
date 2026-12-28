import { type ReactNode, useId } from "react";

const ICONS = {
  /** 上下に離れた 2 つの波。 */
  split: "M1.5 4.5c2.6-3 4.2-3 6.5 0s3.9 3 6.5 0M1.5 11.5c2.6-3 4.2-3 6.5 0s3.9 3 6.5 0",
  /** 交わる 2 本の線。 */
  overlay: "M1.5 3.5c6 0 7 9 13 9M1.5 12.5c6 0 7-9 13-9",
  shrink: "M13.5 6.5h-4v-4M9.5 6.5l4-4M2.5 9.5h4v4M6.5 9.5l-4 4",
  expand: "M9.5 2.5h4v4M13 3 9 7M6.5 13.5h-4v-4M3 13l4-4",
  settings:
    "M8 5.6a2.4 2.4 0 1 0 0 4.8 2.4 2.4 0 0 0 0-4.8M6.8 1.8h2.4l.4 1.8 1.2.7 1.8-.6 1.2 2.1-1.4 1.2v1.9l1.4 1.3-1.2 2.1-1.8-.6-1.2.7-.4 1.8H6.8l-.4-1.8-1.2-.7-1.8.6-1.2-2.1 1.4-1.3V7L2.2 5.8l1.2-2.1 1.8.6 1.2-.7z",
  warning: "M8 2.2 14.6 13.6H1.4zM8 6.5v3.3M8 11.7v.1",
  unplugged: "M6 2v3M10 2v3M4.5 5h7v2.5a3.5 3.5 0 0 1-7 0zM8 11v3M2 2.5l12 11.5",
  mic: "M8 1.8a2.1 2.1 0 0 1 2.1 2.1v3.6a2.1 2.1 0 0 1-4.2 0V3.9A2.1 2.1 0 0 1 8 1.8M3.4 7.4a4.6 4.6 0 0 0 9.2 0M8 12v2.2",
  close: "m3.5 3.5 9 9M12.5 3.5l-9 9",
  copy: "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3",
  done: "m3 8.5 3.5 3.5L13 4.5",
};

export type IconName = keyof typeof ICONS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 16 16" aria-hidden>
      <path d={ICONS[name]} />
    </svg>
  );
}

/** 異常をアイコンだけで示す。何が起きているかはマウスを乗せると出る。 */
export function Problem({ icon, detail }: { icon: IconName; detail: string }) {
  return (
    <span className="problem" role="img" aria-label={detail} title={detail}>
      <Icon name={icon} />
    </span>
  );
}

interface IconButtonProps {
  icon: IconName;
  label: string;
  className?: string;
  onClick: () => void;
}

export function IconButton({ icon, label, className = "", onClick }: IconButtonProps) {
  return (
    <button className={`icon-button ${className}`} title={label} aria-label={label} onClick={onClick}>
      <Icon name={icon} />
    </button>
  );
}

interface SegmentedProps<T extends string> {
  label: string;
  value: T;
  options: { value: T; content: ReactNode; title?: string }[];
  onChange: (value: T) => void;
}

export function Segmented<T extends string>({ label, value, options, onChange }: SegmentedProps<T>) {
  const name = useId();
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((option) => (
        <label key={option.value} title={option.title}>
          <input
            type="radio"
            name={name}
            aria-label={option.title}
            checked={value === option.value}
            onChange={() => onChange(option.value)}
          />
          {option.content}
        </label>
      ))}
    </div>
  );
}
