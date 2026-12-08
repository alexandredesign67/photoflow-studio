import { useRef, useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import type { ColorGrade, CurvePoint, DevelopParams, HslMix, NoiseReduction, Sharpening, ToneCurve, Wheel } from "../lib/api";
import { cx } from "../components/ui";

export const DEFAULT_CURVE: ToneCurve = { rgb: [], r: [], g: [], b: [] };
export const DEFAULT_HSL: HslMix = { hue: Array(8).fill(0), sat: Array(8).fill(0), lum: Array(8).fill(0) };
const W0: Wheel = { hue: 0, sat: 0, lum: 0 };
export const DEFAULT_GRADE: ColorGrade = { shadows: { ...W0 }, midtones: { ...W0 }, highlights: { ...W0 }, global: { ...W0 }, blending: 50, balance: 0 };
export const DEFAULT_SHARPEN: Sharpening = { amount: 0, radius: 1, detail: 25, masking: 0 };
export const DEFAULT_NOISE: NoiseReduction = { luminance: 0, lumDetail: 50, lumContrast: 0, color: 0, colorDetail: 50, colorSmoothness: 50 };

/** Alterações feitas por um painel: função sobre os ajustes atuais. */
export type Update = (fn: (p: DevelopParams) => DevelopParams) => void;
export type Gesture = { begin: () => void; end: () => void };

// ---------------------------------------------------------------- base

export function Section({ title, active, onReset, children, defaultOpen = false }: {
  title: string; active: boolean; onReset: () => void; children: ReactNode; defaultOpen?: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className="border-b border-edge">
      <div className="flex items-center px-3 pt-3 pb-1.5">
        <button className="flex flex-1 items-center gap-1 text-left text-[10.5px] font-semibold tracking-[0.12em] text-ink-3 uppercase hover:text-ink" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          {title}
          {active ? <span className="ml-1 h-1.5 w-1.5 rounded-full bg-accent" title="Com ajustes" /> : null}
        </button>
        {active ? <button className="text-[10.5px] text-ink-3 hover:text-ink" onClick={onReset} title="Zerar esta seção">Zerar</button> : null}
      </div>
      {open ? <div className="px-3 pb-2">{children}</div> : null}
    </div>
  );
}

export function Slider({ label, value, min, max, step, def, onChange, gesture, disabled, fmt, track, hint, dot }: {
  label: string; value: number; min: number; max: number; step: number; def: number;
  onChange: (v: number) => void; gesture: Gesture; disabled?: boolean; fmt?: (v: number) => string; track?: string; hint?: string; dot?: string;
}) {
  const show = fmt ? fmt(value) : `${value > 0 && min < 0 ? "+" : ""}${Math.round(value)}`;
  return (
    <div className="py-0.5" title={hint}>
      <div className="flex items-center justify-between text-[12px]">
        <span className={cx("flex items-center gap-1.5", value !== def ? "text-ink" : "text-ink-2")} onDoubleClick={() => { gesture.begin(); onChange(def); gesture.end(); }}>
          {dot ? <span className="h-2.5 w-2.5 rounded-full" style={{ background: dot }} /> : null}{label}
        </span>
        <span className="tnum text-[11.5px] text-ink-3">{show}</span>
      </div>
      <input type="range" min={min} max={max} step={step} value={value} disabled={disabled} aria-label={label}
        onPointerDown={gesture.begin} onPointerUp={gesture.end} onKeyDown={(e) => { if (!e.repeat) gesture.begin(); }} onKeyUp={gesture.end}
        onChange={(e) => onChange(Number(e.target.value))}
        onDoubleClick={() => { gesture.begin(); onChange(def); gesture.end(); }}
        className="w-full accent-[var(--color-accent,#3b82f6)]"
        style={track ? { background: track, borderRadius: 4, height: 6 } : undefined} />
    </div>
  );
}

// ---------------------------------------------------------------- curva de tons

/** Mesma interpolação monotônica do motor (Fritsch–Carlson), para desenhar a curva. */
export function curveFn(pts: CurvePoint[]): (x: number) => number {
  if (pts.length < 2) return (x) => x;
  const n = pts.length;
  const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
  const d = xs.slice(0, -1).map((_, i) => (ys[i + 1] - ys[i]) / Math.max(1e-6, xs[i + 1] - xs[i]));
  const m = new Array(n).fill(0);
  m[0] = d[0]; m[n - 1] = d[n - 2];
  for (let i = 1; i < n - 1; i++) m[i] = d[i - 1] * d[i] <= 0 ? 0 : (d[i - 1] + d[i]) / 2;
  for (let i = 0; i < n - 1; i++) {
    if (d[i] === 0) { m[i] = 0; m[i + 1] = 0; continue; }
    const a = m[i] / d[i], b = m[i + 1] / d[i], s = a * a + b * b;
    if (s > 9) { const t = 3 / Math.sqrt(s); m[i] = t * a * d[i]; m[i + 1] = t * b * d[i]; }
  }
  return (t) => {
    if (t <= xs[0]) return ys[0];
    if (t >= xs[n - 1]) return ys[n - 1];
    let i = 0;
    while (i < n - 2 && xs[i + 1] <= t) i++;
    const h = Math.max(1e-6, xs[i + 1] - xs[i]), s = (t - xs[i]) / h, s2 = s * s, s3 = s2 * s;
    const v = (2 * s3 - 3 * s2 + 1) * ys[i] + (s3 - 2 * s2 + s) * h * m[i] + (-2 * s3 + 3 * s2) * ys[i + 1] + (s3 - s2) * h * m[i + 1];
    return Math.min(1, Math.max(0, v));
  };
}

type Ch = keyof ToneCurve;
const CH: Array<{ id: Ch; label: string; color: string }> = [
  { id: "rgb", label: "RGB", color: "#e5e7eb" },
  { id: "r", label: "Vermelho", color: "#ef4444" },
  { id: "g", label: "Verde", color: "#22c55e" },
  { id: "b", label: "Azul", color: "#3b82f6" },
];
const isDiagonal = (pts: CurvePoint[]) => pts.every((p) => Math.abs(p[0] - p[1]) < 1e-4);

export function CurveEditor({ curve, update, gesture, disabled, hist }: {
  curve: ToneCurve; update: Update; gesture: Gesture; disabled?: boolean; hist: Uint32Array | null;
}) {
  const [ch, setCh] = useState<Ch>("rgb");
  const ref = useRef<SVGSVGElement>(null);
  const drag = useRef<{ index: number } | null>(null);
  const S = 232;
  const pts: CurvePoint[] = curve[ch].length >= 2 ? curve[ch] : [[0, 0], [1, 1]];
  const color = CH.find((c) => c.id === ch)!.color;

  const setPts = (next: CurvePoint[]) => update((p) => ({ ...p, curve: { ...p.curve, [ch]: isDiagonal(next) ? [] : next } }));
  const toXY = (e: React.PointerEvent): CurvePoint => {
    const r = ref.current!.getBoundingClientRect();
    return [Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)), Math.min(1, Math.max(0, 1 - (e.clientY - r.top) / r.height))];
  };
  const down = (e: React.PointerEvent) => {
    if (disabled) return;
    e.preventDefault();
    (e.target as Element).setPointerCapture?.(e.pointerId);
    const [x, y] = toXY(e);
    // Ponto próximo (8 px) é arrastado; senão, cria um ponto novo na curva.
    let idx = pts.findIndex((p) => Math.hypot((p[0] - x) * S, (p[1] - y) * S) < 9);
    gesture.begin();
    if (idx < 0) {
      if (pts.length >= 16) return;
      const nx: CurvePoint = [x, curveFn(pts)(x)];
      const next = [...pts, nx].sort((a, b) => a[0] - b[0]);
      idx = next.indexOf(nx);
      setPts(next);
    }
    drag.current = { index: idx };
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const [x, y] = toXY(e);
    const next = pts.map((p) => [...p] as CurvePoint);
    const i = d.index;
    const lo = i === 0 ? 0 : next[i - 1][0] + 0.01;
    const hi = i === next.length - 1 ? 1 : next[i + 1][0] - 0.01;
    next[i] = [Math.min(hi, Math.max(lo, x)), y];
    setPts(next);
  };
  const up = () => { if (drag.current) { drag.current = null; gesture.end(); } };
  const remove = (i: number) => {
    if (i === 0 || i === pts.length - 1) return;
    gesture.begin();
    setPts(pts.filter((_, k) => k !== i));
    gesture.end();
  };

  const f = curveFn(pts);
  const path = Array.from({ length: 65 }, (_, k) => { const x = k / 64; return `${k ? "L" : "M"}${x * S},${(1 - f(x)) * S}`; }).join(" ");
  // Histograma de fundo (luminância aproximada: média dos canais, ou do canal escolhido).
  let histPath = "";
  if (hist) {
    const col = (i: number) => (ch === "r" ? hist[i] : ch === "g" ? hist[256 + i] : ch === "b" ? hist[512 + i] : (hist[i] + hist[256 + i] + hist[512 + i]) / 3);
    let max = 1;
    for (let i = 1; i < 255; i++) max = Math.max(max, col(i));
    const sm = Math.sqrt(max);
    histPath = `M0,${S} ` + Array.from({ length: 256 }, (_, i) => `L${(i / 255) * S},${S - Math.min(1, Math.sqrt(col(i)) / sm) * S * 0.9}`).join(" ") + ` L${S},${S} Z`;
  }
  return (
    <div>
      <div className="mb-2 flex gap-1" role="tablist" aria-label="Canal da curva">
        {CH.map((c) => (
          <button key={c.id} role="tab" aria-selected={ch === c.id} onClick={() => setCh(c.id)} title={c.label}
            className={cx("flex h-6 flex-1 items-center justify-center gap-1 rounded text-[11px]", ch === c.id ? "bg-panel-3 text-ink" : "text-ink-3 hover:bg-panel-2")}>
            <span className="h-2 w-2 rounded-full" style={{ background: c.color }} />{c.id === "rgb" ? "RGB" : c.id.toUpperCase()}
            {curve[c.id].length ? <span className="h-1 w-1 rounded-full bg-accent" /> : null}
          </button>
        ))}
      </div>
      <svg ref={ref} viewBox={`0 0 ${S} ${S}`} className={cx("aspect-square w-full touch-none rounded-sm bg-black/40", disabled ? "opacity-50" : "cursor-crosshair")}
        onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} role="img" aria-label={`Curva de tons, canal ${CH.find((c) => c.id === ch)!.label}`}>
        {histPath ? <path d={histPath} fill="rgba(255,255,255,0.07)" /> : null}
        {[1, 2, 3].map((k) => (
          <g key={k} stroke="rgba(255,255,255,0.08)">
            <line x1={(k * S) / 4} y1={0} x2={(k * S) / 4} y2={S} />
            <line x1={0} y1={(k * S) / 4} x2={S} y2={(k * S) / 4} />
          </g>
        ))}
        <line x1={0} y1={S} x2={S} y2={0} stroke="rgba(255,255,255,0.15)" strokeDasharray="3 3" />
        <path d={path} fill="none" stroke={color} strokeWidth={2} />
        {pts.map((p, i) => (
          <circle key={i} cx={p[0] * S} cy={(1 - p[1]) * S} r={5} fill="#0b0b0d" stroke={color} strokeWidth={2}
            onDoubleClick={(e) => { e.stopPropagation(); remove(i); }} />
        ))}
      </svg>
      <p className="mt-1 text-[10.5px] text-ink-3">Clique para criar ponto, arraste para mover, duplo clique no ponto remove.</p>
    </div>
  );
}

// ---------------------------------------------------------------- HSL

export const BANDS = [
  { label: "Vermelho", color: "#e5484d" },
  { label: "Laranja", color: "#f5862a" },
  { label: "Amarelo", color: "#f2d43b" },
  { label: "Verde", color: "#46a758" },
  { label: "Azul-piscina", color: "#12a5b8" },
  { label: "Azul", color: "#3e63dd" },
  { label: "Púrpura", color: "#8e4ec6" },
  { label: "Magenta", color: "#d6409f" },
];
const BAND_HUE = [0, 30, 55, 120, 185, 225, 270, 310];

export function HslPanel({ hsl, update, gesture, disabled }: { hsl: HslMix; update: Update; gesture: Gesture; disabled?: boolean }) {
  const [tab, setTab] = useState<keyof HslMix>("hue");
  const tabs: Array<[keyof HslMix, string]> = [["hue", "Matiz"], ["sat", "Saturação"], ["lum", "Luminância"]];
  const track = (i: number) => {
    const h = BAND_HUE[i];
    if (tab === "hue") return `linear-gradient(90deg, hsl(${h - 30} 70% 50%), hsl(${h} 70% 50%), hsl(${h + 30} 70% 50%))`;
    if (tab === "sat") return `linear-gradient(90deg, hsl(${h} 0% 50%), hsl(${h} 85% 50%))`;
    return `linear-gradient(90deg, hsl(${h} 70% 15%), hsl(${h} 70% 50%), hsl(${h} 70% 85%))`;
  };
  return (
    <div>
      <div className="mb-2 flex gap-1" role="tablist" aria-label="Propriedade do misturador">
        {tabs.map(([k, l]) => (
          <button key={k} role="tab" aria-selected={tab === k} onClick={() => setTab(k)}
            className={cx("h-6 flex-1 rounded text-[11px]", tab === k ? "bg-panel-3 text-ink" : "text-ink-3 hover:bg-panel-2")}>
            {l}{hsl[k].some((v) => v !== 0) ? " •" : ""}
          </button>
        ))}
      </div>
      {BANDS.map((b, i) => (
        <Slider key={b.label} label={b.label} value={hsl[tab][i]} min={-100} max={100} step={1} def={0} disabled={disabled} gesture={gesture} track={track(i)} dot={b.color}
          onChange={(v) => update((p) => ({ ...p, hsl: { ...p.hsl, [tab]: p.hsl[tab].map((x, k) => (k === i ? v : x)) } }))} />
      ))}
    </div>
  );
}

// ---------------------------------------------------------------- correção de cores

function ColorWheel({ label, wheel, onChange, gesture, disabled, size = 112 }: {
  label: string; wheel: Wheel; onChange: (w: Wheel) => void; gesture: Gesture; disabled?: boolean; size?: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const dragging = useRef(false);
  const R = size / 2;
  const set = (e: React.PointerEvent) => {
    const r = ref.current!.getBoundingClientRect();
    const dx = e.clientX - (r.left + r.width / 2), dy = (r.top + r.height / 2) - e.clientY;
    const dist = Math.min(1, Math.hypot(dx, dy) / (r.width / 2));
    const hue = ((Math.atan2(dy, dx) * 180) / Math.PI + 360) % 360;
    onChange({ ...wheel, hue: Math.round(hue), sat: Math.round(dist * 100) });
  };
  const a = (wheel.hue * Math.PI) / 180, d = (wheel.sat / 100) * (R - 6);
  return (
    <div className="flex flex-col items-center">
      <span className={cx("mb-1 text-[11.5px]", wheel.sat || wheel.lum ? "text-ink" : "text-ink-2")}>{label}</span>
      <div ref={ref} role="slider" aria-label={`${label}: matiz ${wheel.hue}°, intensidade ${wheel.sat}`} aria-valuenow={wheel.sat} tabIndex={0}
        className={cx("relative touch-none rounded-full", disabled ? "opacity-50" : "cursor-crosshair")}
        style={{
          width: size, height: size,
          // Matiz em volta (0° = vermelho à direita, sentido anti-horário) e branco no centro.
          background: "radial-gradient(circle, #6b6b6b 0%, rgba(107,107,107,0) 70%), conic-gradient(from 90deg, hsl(0 70% 55%), hsl(300 70% 55%), hsl(240 70% 55%), hsl(180 70% 55%), hsl(120 70% 55%), hsl(60 70% 55%), hsl(0 70% 55%))",
        }}
        onPointerDown={(e) => { if (disabled) return; (e.currentTarget as Element).setPointerCapture(e.pointerId); dragging.current = true; gesture.begin(); set(e); }}
        onPointerMove={(e) => { if (dragging.current) set(e); }}
        onPointerUp={() => { if (dragging.current) { dragging.current = false; gesture.end(); } }}
        onDoubleClick={() => { gesture.begin(); onChange({ ...wheel, hue: 0, sat: 0 }); gesture.end(); }}>
        <span className="pointer-events-none absolute h-3 w-3 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow"
          style={{ left: R + Math.cos(a) * d, top: R - Math.sin(a) * d, background: wheel.sat ? `hsl(${wheel.hue} 70% 55%)` : "#777" }} />
      </div>
      <span className="tnum mt-0.5 text-[10.5px] text-ink-3">{wheel.sat ? `${wheel.hue}° · ${wheel.sat}` : "—"}</span>
      <div className="w-full px-1">
        <Slider label="Luminância" value={wheel.lum} min={-100} max={100} step={1} def={0} gesture={gesture} disabled={disabled} onChange={(v) => onChange({ ...wheel, lum: v })} />
      </div>
    </div>
  );
}

export function GradePanel({ grade, update, gesture, disabled }: { grade: ColorGrade; update: Update; gesture: Gesture; disabled?: boolean }) {
  const set = (k: "shadows" | "midtones" | "highlights" | "global") => (w: Wheel) => update((p) => ({ ...p, grading: { ...p.grading, [k]: w } }));
  return (
    <div>
      <div className="grid grid-cols-2 gap-x-2 gap-y-2">
        <ColorWheel label="Sombras" wheel={grade.shadows} onChange={set("shadows")} gesture={gesture} disabled={disabled} />
        <ColorWheel label="Tons médios" wheel={grade.midtones} onChange={set("midtones")} gesture={gesture} disabled={disabled} />
        <ColorWheel label="Realces" wheel={grade.highlights} onChange={set("highlights")} gesture={gesture} disabled={disabled} />
        <ColorWheel label="Global" wheel={grade.global} onChange={set("global")} gesture={gesture} disabled={disabled} />
      </div>
      <Slider label="Mesclagem" value={grade.blending} min={0} max={100} step={1} def={50} gesture={gesture} disabled={disabled} hint="Quanto sombras, médios e realces se sobrepõem"
        onChange={(v) => update((p) => ({ ...p, grading: { ...p.grading, blending: v } }))} />
      <Slider label="Equilíbrio" value={grade.balance} min={-100} max={100} step={1} def={0} gesture={gesture} disabled={disabled} hint="− mais área para as sombras, + mais área para os realces"
        onChange={(v) => update((p) => ({ ...p, grading: { ...p.grading, balance: v } }))} />
      <p className="mt-1 text-[10.5px] text-ink-3">Arraste dentro da roda: direção = cor, distância do centro = intensidade. Duplo clique zera.</p>
    </div>
  );
}

// ---------------------------------------------------------------- detalhe

const fmtRadius = (v: number) => v.toFixed(1).replace(".", ",");

export function DetailPanel({ sharpening, noise, update, gesture, disabled }: {
  sharpening: Sharpening; noise: NoiseReduction; update: Update; gesture: Gesture; disabled?: boolean;
}) {
  const sh = (k: keyof Sharpening) => (v: number) => update((p) => ({ ...p, sharpening: { ...p.sharpening, [k]: v } }));
  const nr = (k: keyof NoiseReduction) => (v: number) => update((p) => ({ ...p, noise: { ...p.noise, [k]: v } }));
  return (
    <div>
      <div className="mt-1 mb-0.5 text-[11.5px] font-medium text-ink-2">Nitidez</div>
      <Slider label="Intensidade" value={sharpening.amount} min={0} max={150} step={1} def={0} gesture={gesture} disabled={disabled} onChange={sh("amount")} />
      <Slider label="Raio" value={sharpening.radius} min={0.5} max={3} step={0.1} def={1} gesture={gesture} disabled={disabled} fmt={fmtRadius} onChange={sh("radius")} hint="Tamanho das bordas realçadas (pixels da foto inteira)" />
      <Slider label="Detalhe" value={sharpening.detail} min={0} max={100} step={1} def={25} gesture={gesture} disabled={disabled} onChange={sh("detail")} hint="Baixo: menos halos. Alto: realça texturas finas" />
      <Slider label="Máscara" value={sharpening.masking} min={0} max={100} step={1} def={0} gesture={gesture} disabled={disabled} onChange={sh("masking")} hint="0: imagem toda. Mais alto: só as bordas (pele e céu ficam lisos)" />
      <div className="mt-3 mb-0.5 text-[11.5px] font-medium text-ink-2">Redução de ruído</div>
      <Slider label="Luminância" value={noise.luminance} min={0} max={100} step={1} def={0} gesture={gesture} disabled={disabled} onChange={nr("luminance")} />
      <Slider label="Detalhe" value={noise.lumDetail} min={0} max={100} step={1} def={50} gesture={gesture} disabled={disabled || !noise.luminance} onChange={nr("lumDetail")} hint="Mais alto: preserva mais textura" />
      <Slider label="Contraste" value={noise.lumContrast} min={0} max={100} step={1} def={0} gesture={gesture} disabled={disabled || !noise.luminance} onChange={nr("lumContrast")} hint="Devolve parte do contraste local" />
      <Slider label="Cor" value={noise.color} min={0} max={100} step={1} def={0} gesture={gesture} disabled={disabled} onChange={nr("color")} />
      <Slider label="Detalhe" value={noise.colorDetail} min={0} max={100} step={1} def={50} gesture={gesture} disabled={disabled || !noise.color} onChange={nr("colorDetail")} hint="Mais alto: mantém pequenos detalhes coloridos" />
      <Slider label="Suavidade" value={noise.colorSmoothness} min={0} max={100} step={1} def={50} gesture={gesture} disabled={disabled || !noise.color} onChange={nr("colorSmoothness")} hint="Tira manchas grandes de cor" />
      <p className="mt-1 text-[10.5px] text-ink-3">Nitidez e ruído só aparecem de verdade no zoom 1:1 (clique na foto ou tecla Z).</p>
    </div>
  );
}
