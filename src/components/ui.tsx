import type { ComponentProps, ReactNode } from "react";

export function cx(...p: Array<string | false | null | undefined>) {
  return p.filter(Boolean).join(" ");
}

export function Button({ variant = "default", className, ...props }: ComponentProps<"button"> & { variant?: "default" | "primary" | "ghost" | "danger" }) {
  const v = {
    default: "bg-panel-3 border border-edge-strong text-ink hover:bg-[#303036]",
    primary: "bg-accent text-white hover:bg-accent-2 border border-transparent",
    ghost: "text-ink-2 hover:text-ink hover:bg-panel-3 border border-transparent",
    danger: "text-bad border border-bad/30 hover:bg-bad/10",
  }[variant];
  return (
    <button
      className={cx("inline-flex h-7 items-center justify-center gap-1.5 rounded-md px-3 text-[12.5px] font-medium transition-colors disabled:pointer-events-none disabled:opacity-40", v, className)}
      {...props}
    />
  );
}

export function PanelTitle({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex h-8 items-center justify-between px-3 text-[10.5px] font-semibold tracking-[0.12em] text-ink-3 uppercase">
      <span>{children}</span>
      {action}
    </div>
  );
}

export function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-[12px] text-ink-2">{label}</span>
      {children}
      {hint ? <span className="text-[11px] text-ink-3">{hint}</span> : null}
    </label>
  );
}

const inputBase = "rounded-md border border-edge-strong bg-panel-2 px-2.5 text-ink placeholder:text-ink-3 focus:border-accent focus:outline-none";
/** Campo de formulário padrão (largura total). */
export const inputCls = `${inputBase} h-8 w-full text-[13px]`;
/** Campo compacto para barras de ferramentas; a largura vem de quem usa. */
export const inputSmCls = `${inputBase} h-7 text-[12px]`;

export function Stat({ label, value, sub }: { label: string; value: ReactNode; sub?: ReactNode }) {
  return (
    <div className="rounded-lg border border-edge bg-panel p-4">
      <div className="text-[11.5px] text-ink-3">{label}</div>
      <div className="tnum mt-1.5 text-[24px] leading-none font-semibold">{value}</div>
      {sub ? <div className="mt-1.5 text-[11.5px] text-ink-3">{sub}</div> : null}
    </div>
  );
}

export function Meter({ value, label }: { value: number; label?: string }) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <div role="meter" aria-valuenow={Math.round(v)} aria-valuemin={0} aria-valuemax={100} aria-label={label} className="h-1.5 w-full overflow-hidden rounded-full bg-panel-3">
      <div className="h-full rounded-full bg-accent transition-[width] duration-300" style={{ width: `${v}%` }} />
    </div>
  );
}

export function Logo({ size = 22 }: { size?: number }) {
  // Três lâminas de diafragma em movimento: fluxo + fotografia.
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
      <rect width="24" height="24" rx="6" fill="#4c9aff" />
      <path d="M12 4.5a7.5 7.5 0 0 1 6.5 3.75H11z" fill="#fff" opacity=".95" />
      <path d="M18.5 8.25a7.5 7.5 0 0 1 0 7.5L14.75 9.3z" fill="#fff" opacity=".7" />
      <path d="M18.5 15.75A7.5 7.5 0 0 1 5.5 15.75h7.5z" fill="#fff" opacity=".85" />
      <path d="M5.5 15.75a7.5 7.5 0 0 1 0-7.5l3.75 6.45z" fill="#fff" opacity=".55" />
      <circle cx="12" cy="12" r="2.3" fill="#4c9aff" />
    </svg>
  );
}
