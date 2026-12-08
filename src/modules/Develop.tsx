import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { ClipboardCopy, ClipboardPaste, FileDown, FileUp, Layers, Plus, RotateCcw, Trash2, Undo2, X } from "lucide-react";
import {
  api, errMsg, type DevelopParams, type EditRow, type EventRow, type FolderRow, type PhotoQuery, type PhotoRow, type PresetImportResult, type PresetRow,
} from "../lib/api";
import { Button, PanelTitle, cx, inputSmCls } from "../components/ui";
import { basename, fmtInt } from "../lib/format";
import { Badges } from "./Culling";
import {
  CurveEditor, DEFAULT_CURVE, DEFAULT_GRADE, DEFAULT_HSL, DEFAULT_NOISE, DEFAULT_SHARPEN, DetailPanel, GradePanel, HslPanel, Section,
  type Gesture, type Update,
} from "./DevelopPanels";

const STRIP_W = 96;
const src = (p: string | null) => (p ? convertFileSrc(p) : null);

export const DEFAULT_PARAMS: DevelopParams = {
  version: 2, temp: 0, tint: 0, exposure: 0, contrast: 0, highlights: 0, shadows: 0, whites: 0, blacks: 0, vibrance: 0, saturation: 0,
  curve: DEFAULT_CURVE, hsl: DEFAULT_HSL, grading: DEFAULT_GRADE, sharpening: DEFAULT_SHARPEN, noise: DEFAULT_NOISE,
};
type Key = "temp" | "tint" | "exposure" | "contrast" | "highlights" | "shadows" | "whites" | "blacks" | "vibrance" | "saturation";
const BASIC: Key[] = ["temp", "tint", "exposure", "contrast", "highlights", "shadows", "whites", "blacks", "vibrance", "saturation"];

const GROUPS: Array<{ title: string; controls: Array<{ key: Key; label: string; min: number; max: number; step: number; hint?: string }> }> = [
  {
    title: "Balanço de branco",
    controls: [
      { key: "temp", label: "Temperatura", min: -100, max: 100, step: 1, hint: "Relativa ao balanço da câmera: − mais frio, + mais quente" },
      { key: "tint", label: "Matiz", min: -100, max: 100, step: 1, hint: "− mais verde, + mais magenta" },
    ],
  },
  {
    title: "Tom",
    controls: [
      { key: "exposure", label: "Exposição", min: -5, max: 5, step: 0.05, hint: "Em EV (stops)" },
      { key: "contrast", label: "Contraste", min: -100, max: 100, step: 1 },
      { key: "highlights", label: "Realces", min: -100, max: 100, step: 1 },
      { key: "shadows", label: "Sombras", min: -100, max: 100, step: 1 },
      { key: "whites", label: "Brancos", min: -100, max: 100, step: 1 },
      { key: "blacks", label: "Pretos", min: -100, max: 100, step: 1 },
    ],
  },
  {
    title: "Presença",
    controls: [
      { key: "vibrance", label: "Vibração", min: -100, max: 100, step: 1, hint: "Satura mais as cores apagadas" },
      { key: "saturation", label: "Saturação", min: -100, max: 100, step: 1 },
    ],
  },
];
const LABEL: Record<Key, string> = Object.fromEntries(GROUPS.flatMap((g) => g.controls.map((c) => [c.key, c.label]))) as Record<Key, string>;

const fmtVal = (k: Key, v: number) => (k === "exposure" ? `${v > 0 ? "+" : ""}${v.toFixed(2).replace(".", ",")}` : `${v > 0 ? "+" : ""}${Math.round(v)}`);
/** Completa ajustes antigos (versão 1, presets) com os grupos novos no padrão. */
export function normalize(p: Partial<DevelopParams>): DevelopParams {
  return {
    ...DEFAULT_PARAMS, ...p, version: 2,
    curve: { ...DEFAULT_CURVE, ...p.curve },
    hsl: { ...DEFAULT_HSL, ...p.hsl },
    grading: { ...DEFAULT_GRADE, ...p.grading },
    sharpening: { ...DEFAULT_SHARPEN, ...p.sharpening },
    noise: { ...DEFAULT_NOISE, ...p.noise },
  };
}
// Comparação estável (mesma ordem de chaves).
const key = (p: DevelopParams) => {
  const n = normalize(p);
  return JSON.stringify([BASIC.map((k) => n[k]), n.curve.rgb, n.curve.r, n.curve.g, n.curve.b, n.hsl.hue, n.hsl.sat, n.hsl.lum,
    ...(["shadows", "midtones", "highlights", "global"] as const).map((w) => [n.grading[w].hue, n.grading[w].sat, n.grading[w].lum]),
    n.grading.blending, n.grading.balance, Object.values({ ...DEFAULT_SHARPEN, ...n.sharpening }), Object.values({ ...DEFAULT_NOISE, ...n.noise })]);
};
const DEFAULT_KEY = key(DEFAULT_PARAMS);
const same = (a: DevelopParams, b: DevelopParams) => key(a) === key(b);
const isDefault = (p: DevelopParams) => key(p) === DEFAULT_KEY;
const curveOn = (p: DevelopParams) => ["rgb", "r", "g", "b"].some((c) => p.curve[c as "rgb"].length > 0);
const hslOn = (p: DevelopParams) => [...p.hsl.hue, ...p.hsl.sat, ...p.hsl.lum].some((v) => v !== 0);
const gradeOn = (p: DevelopParams) => (["shadows", "midtones", "highlights", "global"] as const).some((w) => p.grading[w].sat !== 0 || p.grading[w].lum !== 0);
const detailOn = (p: DevelopParams) => p.sharpening.amount > 0 || p.noise.luminance > 0 || p.noise.color > 0;
function describe(p0: DevelopParams) {
  const p = normalize(p0);
  const parts = BASIC.filter((k) => p[k] !== 0).map((k) => `${LABEL[k]} ${fmtVal(k, p[k])}`);
  if (curveOn(p)) parts.push("Curva de tons");
  if (hslOn(p)) parts.push("HSL");
  if (gradeOn(p)) parts.push("Correção de cores");
  if (p.sharpening.amount > 0) parts.push(`Nitidez ${Math.round(p.sharpening.amount)}`);
  if (p.noise.luminance > 0 || p.noise.color > 0) parts.push("Redução de ruído");
  return parts.length ? parts.join(", ") : "Sem ajustes";
}

/** Renderização "a mais recente vence": no máximo uma em andamento por vez. */
function useRenderer(photoId: string | null, onError: (m: string) => void) {
  const [url, setUrl] = useState<string | null>(null);
  const [hist, setHist] = useState<Uint32Array | null>(null);
  const [busy, setBusy] = useState(false);
  const inflight = useRef(false);
  const next = useRef<{ id: string; p: DevelopParams } | null>(null);
  const urlRef = useRef<string | null>(null);

  const pump = useCallback(() => {
    if (inflight.current || !next.current) return;
    const job = next.current;
    next.current = null;
    inflight.current = true;
    setBusy(true);
    api.developRender(job.id, job.p)
      .then((r) => {
        const u = URL.createObjectURL(r.jpeg);
        if (urlRef.current) URL.revokeObjectURL(urlRef.current);
        urlRef.current = u;
        setUrl(u);
        setHist(r.histogram);
      })
      .catch((e) => onError(errMsg(e)))
      .finally(() => {
        inflight.current = false;
        if (next.current) pump();
        else setBusy(false);
      });
  }, [onError]);

  const request = useCallback((p: DevelopParams) => {
    if (!photoId) return;
    next.current = { id: photoId, p };
    pump();
  }, [photoId, pump]);

  useEffect(() => () => { if (urlRef.current) URL.revokeObjectURL(urlRef.current); }, []);
  const clear = useCallback(() => {
    if (urlRef.current) URL.revokeObjectURL(urlRef.current);
    urlRef.current = null;
    setUrl(null);
    setHist(null);
  }, []);
  return { url, hist, busy, request, clear };
}

type Region = { url: string; x: number; y: number; w: number; h: number };

/** Zoom 1:1: região da foto em 100%, "a mais recente vence". */
function useRegion(onError: (m: string) => void) {
  const [region, setRegion] = useState<Region | null>(null);
  const [busy, setBusy] = useState(false);
  const inflight = useRef(false);
  const next = useRef<{ id: string; p: DevelopParams; x: number; y: number; w: number; h: number } | null>(null);
  const urlRef = useRef<string | null>(null);
  const pump = useCallback(() => {
    if (inflight.current || !next.current) return;
    const j = next.current;
    next.current = null;
    inflight.current = true;
    setBusy(true);
    api.developRenderRegion(j.id, j.p, j.x, j.y, j.w, j.h)
      .then((r) => {
        const u = URL.createObjectURL(r.jpeg);
        if (urlRef.current) URL.revokeObjectURL(urlRef.current);
        urlRef.current = u;
        setRegion({ url: u, x: r.x, y: r.y, w: r.width, h: r.height });
      })
      .catch((e) => onError(errMsg(e)))
      .finally(() => {
        inflight.current = false;
        if (next.current) pump();
        else setBusy(false);
      });
  }, [onError]);
  const request = useCallback((id: string, p: DevelopParams, x: number, y: number, w: number, h: number) => {
    next.current = { id, p, x, y, w, h };
    pump();
  }, [pump]);
  const clear = useCallback(() => {
    next.current = null;
    if (urlRef.current) URL.revokeObjectURL(urlRef.current);
    urlRef.current = null;
    setRegion(null);
  }, []);
  useEffect(() => () => { if (urlRef.current) URL.revokeObjectURL(urlRef.current); }, []);
  return { region, busy, request, clear };
}

export function Develop({ revision, previewTick }: { revision: number; previewTick: number }) {
  const [folders, setFolders] = useState<FolderRow[]>([]);
  const [events, setEvents] = useState<EventRow[]>([]);
  const [scope, setScope] = useState("all");
  const [onlyPicked, setOnlyPicked] = useState(false);
  const [items, setItems] = useState<PhotoRow[]>([]);
  const [total, setTotal] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [opening, setOpening] = useState(false);
  const [opened, setOpened] = useState<{ id: string; isRaw: boolean; w: number; h: number; fw: number; fh: number } | null>(null);
  const [zoom, setZoom] = useState<{ cx: number; cy: number } | null>(null);
  const viewRef = useRef<HTMLDivElement>(null);
  const fitImgRef = useRef<HTMLImageElement>(null);
  const [view, setView] = useState({ w: 800, h: 600 });
  const panRef = useRef<{ x: number; y: number; cx: number; cy: number; moved: boolean } | null>(null);
  const [params, setParams] = useState<DevelopParams>(DEFAULT_PARAMS);
  const [saved, setSaved] = useState<DevelopParams>(DEFAULT_PARAMS);
  const [undo, setUndo] = useState<DevelopParams[]>([]);
  const [before, setBefore] = useState(false);
  const [history, setHistory] = useState<EditRow[]>([]);
  const [presets, setPresets] = useState<PresetRow[]>([]);
  const [clip, setClip] = useState<DevelopParams | null>(null);
  const [newPreset, setNewPreset] = useState<string | null>(null);
  const [importReport, setImportReport] = useState<PresetImportResult[] | null>(null);
  const [syncAsk, setSyncAsk] = useState(false);
  const [presetAsk, setPresetAsk] = useState<PresetRow | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const stripRef = useRef<HTMLDivElement>(null);
  const [stripLeft, setStripLeft] = useState(0);
  const [stripW, setStripW] = useState(800);
  const reqId = useRef(0);

  const onError = useCallback((m: string) => setError(m), []);
  const current = items[cursor] ?? null;
  const after = useRenderer(opened?.id ?? null, onError);
  const orig = useRenderer(opened?.id ?? null, onError);
  const zoomR = useRegion(onError);
  const dpr = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;

  useEffect(() => {
    Promise.all([api.folders(), api.events(), api.presets()])
      .then(([f, e, p]) => { setFolders(f); setEvents(e); setPresets(p); })
      .catch((e) => setError(errMsg(e)));
  }, [revision]);

  const query = useMemo<PhotoQuery>(() => {
    const [kind, id] = scope.split(":");
    return { folderId: kind === "folder" ? id : undefined, eventId: kind === "event" ? id : undefined, flag: onlyPicked ? 1 : undefined, sort: "capture" };
  }, [scope, onlyPicked]);

  useEffect(() => {
    const id = ++reqId.current;
    api.photos({ ...query, offset: 0, limit: 50000 })
      .then((p) => {
        if (id !== reqId.current) return;
        setItems(p.items);
        setTotal(p.total);
        setCursor(0);
      })
      .catch((e) => setError(errMsg(e)));
  }, [query, revision]);

  // Miniaturas novas (ex.: depois de aplicar um preset em lote) sem perder a posição.
  useEffect(() => {
    if (previewTick === 0) return;
    const t = setTimeout(() => {
      const id = reqId.current;
      api.photos({ ...query, offset: 0, limit: 50000 }).then((p) => {
        if (id !== reqId.current) return;
        const byId = new Map(p.items.map((x) => [x.id, x]));
        setItems((prev) => prev.map((x) => byId.get(x.id) ?? x));
      }).catch(() => {});
    }, 400);
    return () => clearTimeout(t);
  }, [previewTick, query]);

  // Grava a versão quando o usuário para de mexer (e ao trocar de foto).
  const saveNow = useCallback(async (id: string, p: DevelopParams, base: DevelopParams) => {
    if (same(p, base)) return;
    try {
      const v = await api.developSave(id, p, describe(p));
      setSaved(p);
      if (v != null) {
        setItems((prev) => prev.map((x) => (x.id === id ? { ...x, edit_version: v.version, thumb_path: v.thumbPath, preview_path: v.previewPath } : x)));
        api.editHistory(id).then(setHistory).catch(() => {});
      }
    } catch (e) {
      setError(errMsg(e));
    }
  }, []);
  const pendingSave = useRef<{ id: string; p: DevelopParams; base: DevelopParams } | null>(null);
  useEffect(() => {
    if (!opened || same(params, saved)) return;
    pendingSave.current = { id: opened.id, p: params, base: saved };
    const t = setTimeout(() => {
      pendingSave.current = null;
      saveNow(opened.id, params, saved);
    }, 700);
    return () => clearTimeout(t);
  }, [params, saved, opened, saveNow]);

  // Abre a foto atual.
  const currentId = current?.id ?? null;
  useEffect(() => {
    if (!currentId) { setOpened(null); return; }
    const flush = pendingSave.current;
    if (flush) { pendingSave.current = null; saveNow(flush.id, flush.p, flush.base); }
    let alive = true;
    setOpening(true);
    setError(null);
    setBefore(false);
    setZoom(null);
    zoomR.clear();
    after.clear();
    orig.clear();
    api.developOpen(currentId)
      .then((o) => {
        if (!alive) return;
        setOpened({ id: currentId, isRaw: o.isRaw, w: o.width, h: o.height, fw: o.fullWidth, fh: o.fullHeight });
        const p = normalize(o.params);
        setParams(p);
        setSaved(p);
        setUndo([]);
      })
      .catch((e) => { if (alive) { setOpened(null); setError(errMsg(e)); } })
      .finally(() => alive && setOpening(false));
    api.editHistory(currentId).then((h) => alive && setHistory(h)).catch(() => {});
    return () => { alive = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentId]);

  useEffect(() => { if (opened) after.request(params); }, [opened, params, after.request]);
  useEffect(() => { if (opened && before) orig.request(DEFAULT_PARAMS); }, [opened, before, orig.request]);

  // Zoom 1:1.
  useEffect(() => {
    const el = viewRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setView({ w: el.clientWidth, h: el.clientHeight }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const clampCenter = useCallback((cx: number, cy: number) => {
    if (!opened) return { cx, cy };
    const hw = (view.w * dpr) / 2, hh = (view.h * dpr) / 2;
    const c = (v: number, half: number, full: number) => (full <= half * 2 ? full / 2 : Math.min(full - half, Math.max(half, v)));
    return { cx: c(cx, hw, opened.fw), cy: c(cy, hh, opened.fh) };
  }, [opened, view, dpr]);
  useEffect(() => {
    if (!opened || !zoom) return;
    const w = Math.ceil(view.w * dpr), h = Math.ceil(view.h * dpr);
    zoomR.request(opened.id, before ? DEFAULT_PARAMS : params, zoom.cx - w / 2, zoom.cy - h / 2, w, h);
  }, [opened, zoom, view, dpr, before, params, zoomR.request]);
  const zoomAt = (clientX: number, clientY: number) => {
    const img = fitImgRef.current;
    if (!opened || !img) return;
    const r = img.getBoundingClientRect();
    const fx = Math.min(1, Math.max(0, (clientX - r.left) / r.width));
    const fy = Math.min(1, Math.max(0, (clientY - r.top) / r.height));
    setZoom(clampCenter(fx * opened.fw, fy * opened.fh));
  };
  const toggleZoom = useCallback(() => {
    if (!opened) return;
    setZoom((z) => (z ? null : clampCenter(opened.fw / 2, opened.fh / 2)));
  }, [opened, clampCenter]);

  const change = useCallback((p: DevelopParams) => {
    if (!same(params, p)) setUndo((u) => [...u.slice(-199), params]);
    setParams(p);
  }, [params]);
  const setOne = (k: Key, v: number) => setParams((cur) => ({ ...cur, [k]: v }));
  const update: Update = (fn) => setParams((cur) => fn(cur));
  // Um passo de desfazer por gesto (do apertar ao soltar o controle), não por pixel arrastado.
  const gestureStart = useRef<DevelopParams | null>(null);
  const beginGesture = () => { gestureStart.current = params; };
  const endGesture = () => {
    const g = gestureStart.current;
    gestureStart.current = null;
    if (g && !same(g, params)) setUndo((u) => [...u.slice(-199), g]);
  };
  const gesture: Gesture = { begin: beginGesture, end: endGesture };
  const doUndo = useCallback(() => {
    if (!undo.length) return;
    setParams(undo[undo.length - 1]);
    setUndo(undo.slice(0, -1));
  }, [undo]);

  const move = useCallback((d: number) => setCursor((c) => Math.max(0, Math.min(items.length - 1, c + d))), [items.length]);

  const paste = useCallback(() => { if (clip) change({ ...clip }); }, [clip, change]);
  const copy = useCallback(() => { setClip({ ...params }); setNotice("Ajustes copiados"); }, [params]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input:not([type=range]), select, textarea")) return;
      const k = e.key.toLowerCase();
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.shiftKey && k === "c") { e.preventDefault(); copy(); return; }
      if (mod && e.shiftKey && k === "v") { e.preventDefault(); paste(); return; }
      if (mod && k === "z") { e.preventDefault(); doUndo(); return; }
      if (mod || e.altKey) return;
      if (k === "\\") { e.preventDefault(); setBefore((b) => !b); return; }
      if (k === "z") { e.preventDefault(); toggleZoom(); return; }
      if (t.matches("input[type=range]")) return; // as setas ajustam o controle focado
      if (k === "arrowright") { e.preventDefault(); move(1); }
      else if (k === "arrowleft") { e.preventDefault(); move(-1); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [copy, paste, doUndo, move, toggleZoom]);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 2200);
    return () => clearTimeout(t);
  }, [notice]);

  // Tira de miniaturas.
  useEffect(() => {
    const el = stripRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setStripW(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => {
    const el = stripRef.current;
    if (!el) return;
    const x = cursor * STRIP_W;
    if (x < el.scrollLeft || x + STRIP_W > el.scrollLeft + el.clientWidth) el.scrollTo({ left: x - el.clientWidth / 2 + STRIP_W / 2 });
  }, [cursor]);
  const first = Math.max(0, Math.floor(stripLeft / STRIP_W) - 5);
  const last = Math.min(items.length, Math.ceil((stripLeft + stripW) / STRIP_W) + 5);

  const applyPreset = (p: PresetRow) => change(normalize(p.params));
  const savePreset = async () => {
    if (newPreset == null) return;
    try {
      const p = await api.createPreset(newPreset, "", params);
      setPresets((list) => [...list, p].sort((a, b) => a.group_name.localeCompare(b.group_name) || a.name.localeCompare(b.name)));
      setNewPreset(null);
      setNotice(`Preset “${p.name}” criado`);
    } catch (e) { setError(errMsg(e)); }
  };
  const importPresets = async () => {
    try {
      const picked = await openDialog({
        multiple: true,
        title: "Importar presets",
        filters: [{ name: "Presets (Lightroom, PhotoFlow)", extensions: ["xmp", "lrtemplate", "pfpreset"] }],
      });
      const paths = picked == null ? [] : Array.isArray(picked) ? picked : [picked];
      if (paths.length === 0) return;
      const report = await api.importPresets(paths);
      setPresets(await api.presets());
      setImportReport(report);
    } catch (e) { setError(errMsg(e)); }
  };
  const exportPreset = async (p: PresetRow) => {
    try {
      const safe = p.name.replace(/[\\/:*?"<>|]+/g, "-").trim() || "preset";
      const path = await saveDialog({
        title: "Exportar preset",
        defaultPath: `${safe}.pfpreset`,
        filters: [{ name: "Preset do PhotoFlow", extensions: ["pfpreset"] }],
      });
      if (!path) return;
      await api.exportPreset(p.id, path.toLowerCase().endsWith(".pfpreset") ? path : `${path}.pfpreset`);
      setNotice(`Preset “${p.name}” exportado`);
    } catch (e) { setError(errMsg(e)); }
  };
  const removePreset = async (p: PresetRow) => {
    try { await api.deletePreset(p.id); setPresets((l) => l.filter((x) => x.id !== p.id)); }
    catch (e) { setError(errMsg(e)); }
  };
  /** Aplica um preset a todas as fotos da tira (filtro atual) de uma vez. */
  const applyPresetAll = async (p: PresetRow) => {
    setPresetAsk(null);
    try {
      const params = normalize(p.params);
      const others = items.filter((x) => x.id !== opened?.id).map((x) => x.id);
      const n = others.length ? await api.applyEdit(others, params, `Preset ${p.name}`) : 0;
      if (opened) change(params); // a foto aberta também, pelo caminho normal (com desfazer)
      setNotice(`Preset “${p.name}” aplicado a ${fmtInt(n + (opened ? 1 : 0))} fotos; miniaturas sendo refeitas`);
    } catch (e) { setError(errMsg(e)); }
  };
  const syncAll = async () => {
    setSyncAsk(false);
    try {
      const ids = items.filter((x) => x.id !== opened?.id).map((x) => x.id);
      const n = await api.applyEdit(ids, params, `Sincronizado de ${current?.file_name ?? "outra foto"}`);
      setNotice(n ? `Ajustes aplicados a ${fmtInt(n)} fotos; miniaturas sendo refeitas` : "As fotos já tinham esses ajustes");
    } catch (e) { setError(errMsg(e)); }
  };

  const shown = before ? orig.url : after.url;

  return (
    <div className="flex h-full min-h-0">
      {/* Esquerda: presets e histórico */}
      <aside className="flex w-60 shrink-0 flex-col overflow-hidden border-r border-edge bg-panel">
        <PanelTitle action={
          <span className="flex items-center gap-0.5">
            <button className="rounded p-0.5 text-ink-3 hover:bg-panel-3 hover:text-ink" title="Importar presets do Lightroom (.xmp, .lrtemplate) ou do PhotoFlow (.pfpreset)" aria-label="Importar presets" onClick={importPresets}>
              <FileDown size={14} />
            </button>
            <button className="rounded p-0.5 text-ink-3 hover:bg-panel-3 hover:text-ink" title="Novo preset com os ajustes atuais" aria-label="Novo preset" onClick={() => setNewPreset("")} disabled={!opened}>
              <Plus size={14} />
            </button>
          </span>
        }>Presets</PanelTitle>
        {importReport ? <ImportReport report={importReport} onClose={() => setImportReport(null)} /> : null}
        {newPreset != null ? (
          <form className="flex gap-1 px-2 pb-2" onSubmit={(e) => { e.preventDefault(); savePreset(); }}>
            <input autoFocus className={cx(inputSmCls, "min-w-0 flex-1")} placeholder="Nome do preset" value={newPreset} onChange={(e) => setNewPreset(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setNewPreset(null)} />
            <Button type="submit" variant="primary" className="h-7 px-2" disabled={!newPreset.trim()}>Salvar</Button>
          </form>
        ) : null}
        <div className="max-h-[40%] min-h-16 overflow-auto pb-2">
          {presets.length === 0 ? (
            <p className="px-3 text-[11.5px] text-ink-3">Nenhum preset. Ajuste uma foto e clique em + para salvar, ou importe os do Lightroom pelo botão ao lado.</p>
          ) : null}
          {presets.map((p, i) => (
            <div key={p.id}>
            {p.group_name && p.group_name !== presets[i - 1]?.group_name ? (
              <div className="truncate px-3 pb-0.5 pt-1.5 text-[10.5px] font-medium uppercase tracking-wide text-ink-3">{p.group_name}</div>
            ) : null}
            <div className="group mx-1.5 flex items-center rounded-md hover:bg-panel-2">
              <button className="min-w-0 flex-1 truncate px-2 py-1 text-left text-[12.5px] text-ink-2 hover:text-ink" title={describe(p.params)} onClick={() => applyPreset(p)} disabled={!opened}>
                {p.name}
              </button>
              <button className="invisible p-1 text-ink-3 group-hover:visible hover:text-ink" title={`Aplicar a todas as ${fmtInt(items.length)} fotos da tira`} aria-label={`Aplicar preset ${p.name} a todas as fotos da tira`}
                onClick={() => setPresetAsk(p)} disabled={items.length === 0}>
                <Layers size={12} />
              </button>
              <button className="invisible p-1 text-ink-3 group-hover:visible hover:text-ink" title="Exportar preset (.pfpreset)" aria-label={`Exportar preset ${p.name}`} onClick={() => exportPreset(p)}>
                <FileUp size={12} />
              </button>
              <button className="invisible p-1 text-ink-3 group-hover:visible hover:text-bad" title="Excluir preset" aria-label={`Excluir preset ${p.name}`} onClick={() => removePreset(p)}>
                <Trash2 size={12} />
              </button>
            </div>
            {presetAsk?.id === p.id ? (
              <div className="mx-2 my-1 rounded-md border border-edge-strong p-2 text-[11.5px] text-ink-2">
                Aplicar “{p.name}” às {fmtInt(items.length)} fotos da tira? Os ajustes atuais de cada uma são substituídos; dá para voltar pelo histórico.
                <div className="mt-2 flex gap-1">
                  <Button variant="primary" className="h-6 px-2 text-[11.5px]" onClick={() => applyPresetAll(p)}>Aplicar a todas</Button>
                  <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={() => setPresetAsk(null)}>Cancelar</Button>
                </div>
              </div>
            ) : null}
            </div>
          ))}
        </div>
        <PanelTitle>Histórico</PanelTitle>
        <div className="min-h-0 flex-1 overflow-auto pb-2">
          {history.length === 0 ? <p className="px-3 text-[11.5px] text-ink-3">Sem edições gravadas. O original nunca é alterado.</p> : null}
          {history.map((h) => (
            <button key={h.version} onClick={() => change(normalize(h.params))} title={`${h.label}\n${new Date(h.created_at).toLocaleString("pt-BR")}`}
              className={cx("mx-1.5 flex w-[calc(100%-12px)] items-baseline gap-2 rounded-md px-2 py-1 text-left text-[12px] hover:bg-panel-2",
                same(h.params, saved) ? "text-ink" : "text-ink-2")}>
              <span className="tnum shrink-0 text-[10.5px] text-ink-3">v{h.version}</span>
              <span className="min-w-0 flex-1 truncate">{h.label}</span>
            </button>
          ))}
        </div>
      </aside>

      {/* Centro */}
      <section className="flex min-w-0 flex-1 flex-col bg-[#0b0b0d]">
        <div className="flex h-10 shrink-0 items-center gap-2 border-b border-edge bg-panel px-3">
          <select className={cx(inputSmCls, "w-52")} value={scope} onChange={(e) => setScope(e.target.value)} aria-label="Fotos">
            <option value="all">Catálogo inteiro</option>
            {events.length ? <optgroup label="Eventos">{events.map((e) => <option key={e.id} value={`event:${e.id}`}>{e.name}</option>)}</optgroup> : null}
            {folders.length ? <optgroup label="Pastas">{folders.map((f) => <option key={f.id} value={`folder:${f.id}`}>{basename(f.path)}</option>)}</optgroup> : null}
          </select>
          <label className="flex items-center gap-1.5 text-[12px] text-ink-2">
            <input type="checkbox" checked={onlyPicked} onChange={(e) => setOnlyPicked(e.target.checked)} /> Só selecionadas
          </label>
          <div className="ml-auto flex items-center gap-1">
            <button onClick={toggleZoom} aria-pressed={!!zoom} title="Ver em 100% (Z)" disabled={!opened}
              className={cx("h-7 rounded-md px-2 text-[11.5px]", zoom ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}>
              {zoom ? "100%" : "Ajustar"}
            </button>
            <button onClick={() => setBefore((b) => !b)} aria-pressed={before} title="Antes / depois (\\)"
              className={cx("h-7 rounded-md px-2 text-[11.5px]", before ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}>
              {before ? "Antes" : "Depois"}
            </button>
          </div>
        </div>
        {error ? <p className="border-b border-bad/30 bg-bad/10 px-3 py-1.5 text-[12px] text-bad">{error}</p> : null}
        <div ref={viewRef} className={cx("relative min-h-0 flex-1 overflow-hidden", zoom ? "cursor-grab active:cursor-grabbing" : "")}
          onPointerDown={(e) => {
            if (!zoom || e.button !== 0) return;
            (e.currentTarget as Element).setPointerCapture(e.pointerId);
            panRef.current = { x: e.clientX, y: e.clientY, cx: zoom.cx, cy: zoom.cy, moved: false };
          }}
          onPointerMove={(e) => {
            const pr = panRef.current;
            if (!pr) return;
            const dx = e.clientX - pr.x, dy = e.clientY - pr.y;
            if (Math.abs(dx) + Math.abs(dy) > 3) pr.moved = true;
            if (pr.moved) setZoom(clampCenter(pr.cx - dx * dpr, pr.cy - dy * dpr));
          }}
          onPointerUp={() => {
            const pr = panRef.current;
            panRef.current = null;
            if (pr && !pr.moved) setZoom(null);
          }}>
          {zoom && opened ? (
            zoomR.region ? (
              <img src={zoomR.region.url} alt={current?.file_name ?? ""} draggable={false} className="absolute max-w-none select-none"
                style={{
                  width: zoomR.region.w / dpr, height: zoomR.region.h / dpr,
                  left: view.w / 2 - (zoom.cx - zoomR.region.x) / dpr, top: view.h / 2 - (zoom.cy - zoomR.region.y) / dpr,
                  imageRendering: "pixelated",
                }} />
            ) : <p className="absolute inset-0 flex items-center justify-center text-[13px] text-ink-3">Carregando a foto em 100%…</p>
          ) : (
            <div className="flex h-full w-full items-center justify-center p-3">
              {shown ? (
                <img ref={fitImgRef} src={shown} alt={current?.file_name ?? ""} draggable={false} title="Clique para ver em 100% (Z)"
                  className="max-h-full max-w-full cursor-zoom-in object-contain" onClick={(e) => zoomAt(e.clientX, e.clientY)} />
              ) : current && src(current.preview_path) && opening ? (
                <img src={src(current.preview_path)!} alt="" draggable={false} className="max-h-full max-w-full object-contain opacity-50" />
              ) : (
                <p className="text-[13px] text-ink-3">{items.length === 0 ? "Nenhuma foto neste filtro." : opening ? "Abrindo original…" : ""}</p>
              )}
            </div>
          )}
          {before ? <span className="absolute top-3 left-3 rounded bg-black/60 px-1.5 py-0.5 text-[11px] text-ink-2">Antes (sem ajustes)</span> : null}
          {zoom ? <span className="absolute top-3 left-1/2 -translate-x-1/2 rounded bg-black/60 px-1.5 py-0.5 text-[11px] text-ink-2">100% · arraste para mover, clique para sair</span> : null}
          {opening || after.busy || (zoom && zoomR.busy) ? <span className="absolute top-3 right-3 rounded bg-black/60 px-1.5 py-0.5 text-[11px] text-ink-3">{opening ? "Abrindo original…" : "Revelando…"}</span> : null}
          {notice ? <span className="absolute bottom-3 left-1/2 -translate-x-1/2 rounded-md bg-panel-3 px-3 py-1.5 text-[12px] text-ink shadow">{notice}</span> : null}
        </div>
        {current ? (
          <div className="flex h-8 shrink-0 items-center gap-4 border-t border-edge bg-panel px-3 text-[12px]">
            <span className="font-medium text-ink">{current.file_name}</span>
            <span className="tnum text-ink-3">{fmtInt(cursor + 1)} de {fmtInt(total)}</span>
            {opened ? <span className="tnum text-ink-3">edição em {fmtInt(opened.w)}×{fmtInt(opened.h)}{opened.isRaw ? " a partir do RAW" : ""}</span> : null}
            <span className="ml-auto text-ink-3">{same(params, saved) ? (current.edit_version ? `versão ${current.edit_version} gravada` : "sem edição") : "gravando…"}</span>
          </div>
        ) : null}
        <div ref={stripRef} className="relative h-[84px] shrink-0 overflow-x-auto overflow-y-hidden border-t border-edge bg-panel" onScroll={(e) => setStripLeft(e.currentTarget.scrollLeft)}>
          <div style={{ width: items.length * STRIP_W, height: 1 }} />
          {items.slice(first, last).map((p, k) => {
            const i = first + k;
            const t = src(p.thumb_path);
            return (
              <button key={p.id} onClick={() => setCursor(i)} title={p.file_name} style={{ left: i * STRIP_W + 4, width: STRIP_W - 8 }}
                className={cx("absolute top-1.5 flex h-[68px] items-center justify-center overflow-hidden rounded-sm bg-black/40", i === cursor ? "ring-2 ring-accent" : "hover:ring-1 hover:ring-edge-strong")}>
                {t ? <img src={t} alt="" draggable={false} loading="lazy" decoding="async" className="max-h-full max-w-full object-contain" /> : <span className="text-[10px] text-ink-3">{p.format.toUpperCase()}</span>}
                <Badges photo={p} />
                {p.edit_version ? <span className="absolute top-0.5 left-0.5 rounded-sm bg-accent/90 px-1 text-[9px] text-white" title="Editada no PhotoFlow">E</span> : null}
              </button>
            );
          })}
        </div>
        <div className="flex h-6 shrink-0 items-center border-t border-edge bg-panel px-3 text-[11px] text-ink-3">
          <span className="ml-auto">← → foto · Z ou clique: 100% · \ antes/depois · Ctrl+Z desfazer · Ctrl+Shift+C/V copiar/colar ajustes · duplo clique no controle zera</span>
        </div>
      </section>

      {/* Direita: histograma e controles */}
      <aside className="w-80 shrink-0 overflow-auto border-l border-edge bg-panel">
        <PanelTitle>Histograma</PanelTitle>
        <Histogram data={before ? orig.hist : after.hist} />
        <div className="flex flex-wrap gap-1 px-3 pt-3">
          <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={doUndo} disabled={!undo.length} title="Desfazer (Ctrl+Z)"><Undo2 size={12} />Desfazer</Button>
          <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={() => change({ ...DEFAULT_PARAMS })} disabled={!opened || isDefault(params)} title="Zerar todos os ajustes"><RotateCcw size={12} />Redefinir</Button>
          <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={copy} disabled={!opened} title="Copiar ajustes (Ctrl+Shift+C)"><ClipboardCopy size={12} />Copiar</Button>
          <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={paste} disabled={!opened || !clip} title="Colar ajustes (Ctrl+Shift+V)"><ClipboardPaste size={12} />Colar</Button>
        </div>
        {GROUPS.map((g) => (
          <div key={g.title} className="border-b border-edge px-3 pt-3 pb-2">
            <div className="mb-1.5 text-[10.5px] font-semibold tracking-[0.12em] text-ink-3 uppercase">{g.title}</div>
            {g.controls.map((c) => (
              <div key={c.key} className="py-1" title={c.hint}>
                <div className="flex items-center justify-between text-[12px]">
                  <span className={params[c.key] !== 0 ? "text-ink" : "text-ink-2"} onDoubleClick={() => change({ ...params, [c.key]: 0 })}>{c.label}</span>
                  <span className="tnum text-[11.5px] text-ink-3">{fmtVal(c.key, params[c.key])}</span>
                </div>
                <input type="range" min={c.min} max={c.max} step={c.step} value={params[c.key]} disabled={!opened} aria-label={c.label}
                  onPointerDown={beginGesture} onPointerUp={endGesture} onKeyDown={(e) => { if (!e.repeat) beginGesture(); }} onKeyUp={endGesture}
                  onChange={(e) => setOne(c.key, Number(e.target.value))}
                  onDoubleClick={() => change({ ...params, [c.key]: 0 })}
                  className="w-full accent-[var(--color-accent,#3b82f6)]" />
              </div>
            ))}
          </div>
        ))}
        <Section title="Curva de tons" active={curveOn(params)} onReset={() => change({ ...params, curve: DEFAULT_CURVE })}>
          <CurveEditor curve={params.curve} update={update} gesture={gesture} disabled={!opened} hist={before ? orig.hist : after.hist} />
        </Section>
        <Section title="Misturador de cores (HSL)" active={hslOn(params)} onReset={() => change({ ...params, hsl: DEFAULT_HSL })}>
          <HslPanel hsl={params.hsl} update={update} gesture={gesture} disabled={!opened} />
        </Section>
        <Section title="Correção de cores" active={gradeOn(params)} onReset={() => change({ ...params, grading: DEFAULT_GRADE })}>
          <GradePanel grade={params.grading} update={update} gesture={gesture} disabled={!opened} />
        </Section>
        <Section title="Detalhe" active={detailOn(params)} onReset={() => change({ ...params, sharpening: DEFAULT_SHARPEN, noise: DEFAULT_NOISE })}>
          <DetailPanel sharpening={params.sharpening} noise={params.noise} update={update} gesture={gesture} disabled={!opened} />
        </Section>
        <div className="px-3 py-3">
          {syncAsk ? (
            <div className="rounded-md border border-edge-strong p-2 text-[12px] text-ink-2">
              Aplicar estes ajustes a {fmtInt(Math.max(0, items.length - 1))} outras fotos da tira? Cada uma ganha uma versão nova; dá para voltar pelo histórico.
              <div className="mt-2 flex gap-1">
                <Button variant="primary" className="h-6 px-2 text-[11.5px]" onClick={syncAll}>Aplicar</Button>
                <Button variant="ghost" className="h-6 px-2 text-[11.5px]" onClick={() => setSyncAsk(false)}>Cancelar</Button>
              </div>
            </div>
          ) : (
            <Button className="w-full" onClick={() => setSyncAsk(true)} disabled={!opened || items.length < 2} title="Mesmos ajustes para todas as fotos da tira (filtro atual)">
              Sincronizar com a tira ({fmtInt(Math.max(0, items.length - 1))})
            </Button>
          )}
          <p className="mt-3 text-[11px] leading-relaxed text-ink-3">
            Edição não destrutiva: os ajustes ficam no catálogo como versões; o arquivo original só é lido.
            {opened?.isRaw ? " RAW revelado pelo motor do PhotoFlow (perfil neutro; o estilo de imagem da câmera não é aplicado)." : ""}
          </p>
        </div>
      </aside>
    </div>
  );
}

function Histogram({ data }: { data: Uint32Array | null }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    const ctx = c?.getContext("2d");
    if (!c || !ctx) return;
    const W = c.width, H = c.height;
    ctx.clearRect(0, 0, W, H);
    if (!data) return;
    // Escala pela raiz: picos não achatam o resto; ignora os extremos (0 e 255) na escala.
    let max = 1;
    for (let ch = 0; ch < 3; ch++) for (let i = 1; i < 255; i++) max = Math.max(max, data[ch * 256 + i]);
    const sm = Math.sqrt(max);
    ctx.globalCompositeOperation = "lighter";
    const colors = ["rgba(230,70,70,0.75)", "rgba(70,200,90,0.75)", "rgba(80,120,240,0.75)"];
    for (let ch = 0; ch < 3; ch++) {
      ctx.fillStyle = colors[ch];
      ctx.beginPath();
      ctx.moveTo(0, H);
      for (let i = 0; i < 256; i++) {
        const v = Math.min(1, Math.sqrt(data[ch * 256 + i]) / sm);
        ctx.lineTo((i / 255) * W, H - v * (H - 2));
      }
      ctx.lineTo(W, H);
      ctx.closePath();
      ctx.fill();
    }
    ctx.globalCompositeOperation = "source-over";
  }, [data]);
  const clipped = (i: number) => (data ? data[i] + data[256 + i] + data[512 + i] : 0);
  const n = data ? data.slice(0, 256).reduce((a, b) => a + b, 0) : 0;
  const pct = (v: number) => (n ? `${((v / 3 / n) * 100).toFixed(1).replace(".", ",")}%` : "—");
  return (
    <div className="px-3">
      <canvas ref={ref} width={256} height={96} className="h-24 w-full rounded-sm bg-black/40" aria-label="Histograma RGB da revelação" role="img" />
      <div className="tnum mt-1 flex justify-between text-[10.5px] text-ink-3">
        <span title="Pixels em preto puro (média dos canais)">pretos {pct(clipped(0))}</span>
        <span title="Pixels em branco puro (média dos canais)">brancos {pct(clipped(255))}</span>
      </div>
    </div>
  );
}

/** O que foi importado e o que ficou de fora de cada preset (conversão aproximada). */
function ImportReport({ report, onClose }: { report: PresetImportResult[]; onClose: () => void }) {
  const ok = report.filter((r) => r.ok);
  const fromLr = ok.some((r) => r.source === "Lightroom");
  return (
    <div className="mx-2 mb-2 max-h-56 overflow-auto rounded-md border border-edge bg-panel-2 p-2 text-[11.5px]">
      <div className="mb-1 flex items-start gap-1">
        <p className="flex-1 font-medium text-ink">
          {ok.length === report.length ? `${fmtInt(ok.length)} preset${ok.length === 1 ? "" : "s"} importado${ok.length === 1 ? "" : "s"}`
            : `${fmtInt(ok.length)} de ${fmtInt(report.length)} importados`}
        </p>
        <button className="rounded p-0.5 text-ink-3 hover:text-ink" aria-label="Fechar relatório" onClick={onClose}><X size={12} /></button>
      </div>
      {fromLr ? (
        <p className="mb-1.5 text-ink-3">Do Lightroom o resultado fica parecido, não idêntico: o motor de revelação é outro. Confira numa foto antes de usar em lote.</p>
      ) : null}
      <ul className="space-y-1">
        {report.map((r, i) => (
          <li key={i}>
            {r.ok ? (
              <>
                <span className="text-ink-2">{r.name}</span>
                {r.ignored.length ? <span className="text-ink-3"> — sem: {r.ignored.join(", ")}</span> : null}
              </>
            ) : (
              <span className="text-bad">{r.file}: {r.error}</span>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}
