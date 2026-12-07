import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Check, Columns2, Star, Undo2, X, ZoomIn } from "lucide-react";
import { api, errMsg, type CullCounts, type EventRow, type FolderRow, type PhotoQuery, type PhotoRow } from "../lib/api";
import { cx, inputSmCls } from "../components/ui";
import { basename, fmtInt } from "../lib/format";

const PAGE = 300;
const STRIP_W = 108;

const src = (p: string | null) => (p ? convertFileSrc(p) : null);

type Filter = "all" | "unflagged" | "picked" | "rejected" | "unrated" | "r1" | "r2" | "r3" | "r4" | "r5";
const FILTERS: Array<{ id: Filter; label: string }> = [
  { id: "all", label: "Todas" },
  { id: "unflagged", label: "Sem marcação" },
  { id: "picked", label: "Selecionadas" },
  { id: "rejected", label: "Rejeitadas" },
  { id: "unrated", label: "Sem estrelas" },
  { id: "r1", label: "★ 1+" },
  { id: "r2", label: "★ 2+" },
  { id: "r3", label: "★ 3+" },
  { id: "r4", label: "★ 4+" },
  { id: "r5", label: "★ 5" },
];

function filterQuery(f: Filter): Partial<PhotoQuery> {
  switch (f) {
    case "unflagged": return { flag: 0 };
    case "picked": return { flag: 1 };
    case "rejected": return { flag: -1 };
    case "unrated": return { unrated: true };
    case "all": return {};
    default: return { minRating: Number(f.slice(1)) };
  }
}

/** Uma alteração desfazível: o valor anterior de cada foto. */
type Change = { field: "rating" | "flag"; before: Map<string, number> };

const AUTO_KEY = "pf.culling.autoAdvance";

export function Culling({ revision, previewTick }: { revision: number; previewTick: number }) {
  const [folders, setFolders] = useState<FolderRow[]>([]);
  const [events, setEvents] = useState<EventRow[]>([]);
  const [scope, setScope] = useState("all");
  const [filter, setFilter] = useState<Filter>("all");
  const [items, setItems] = useState<PhotoRow[]>([]);
  const [total, setTotal] = useState(0);
  const [cursor, setCursor] = useState(0);
  const [counts, setCounts] = useState<CullCounts | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [auto, setAuto] = useState(() => localStorage.getItem(AUTO_KEY) !== "0");
  const [compare, setCompare] = useState<PhotoRow | null>(null);
  const [zoom, setZoom] = useState(false);
  const [undo, setUndo] = useState<Change[]>([]);
  const reqId = useRef(0);
  const stripRef = useRef<HTMLDivElement>(null);
  const [stripLeft, setStripLeft] = useState(0);
  const [stripW, setStripW] = useState(800);

  useEffect(() => localStorage.setItem(AUTO_KEY, auto ? "1" : "0"), [auto]);

  useEffect(() => {
    Promise.all([api.folders(), api.events()])
      .then(([f, e]) => { setFolders(f); setEvents(e); })
      .catch((e) => setError(errMsg(e)));
  }, [revision]);

  const scopeQuery = useMemo<PhotoQuery>(() => {
    const [kind, id] = scope.split(":");
    return { folderId: kind === "folder" ? id : undefined, eventId: kind === "event" ? id : undefined, sort: "capture" };
  }, [scope]);
  const query = useMemo<PhotoQuery>(() => ({ ...scopeQuery, ...filterQuery(filter) }), [scopeQuery, filter]);

  const refreshCounts = useCallback(() => {
    api.cullCounts(scopeQuery).then(setCounts).catch(() => {});
  }, [scopeQuery]);
  useEffect(refreshCounts, [refreshCounts, revision]);

  // Nova consulta: recomeça do início. Fotos marcadas continuam na tira até a próxima consulta,
  // para a triagem não "pular" fotos ao filtrar por "Sem marcação".
  useEffect(() => {
    const id = ++reqId.current;
    setLoading(true);
    api.photos({ ...query, offset: 0, limit: PAGE })
      .then((p) => {
        if (id !== reqId.current) return;
        setItems(p.items);
        setTotal(p.total);
        setCursor(0);
        setCompare(null);
        setError(null);
        stripRef.current?.scrollTo({ left: 0 });
      })
      .catch((e) => id === reqId.current && setError(errMsg(e)))
      .finally(() => id === reqId.current && setLoading(false));
  }, [query, revision]);

  const loadMore = useCallback(() => {
    if (loading || items.length >= total) return;
    const id = reqId.current;
    setLoading(true);
    api.photos({ ...query, offset: items.length, limit: PAGE })
      .then((p) => id === reqId.current && setItems((prev) => [...prev, ...p.items]))
      .catch((e) => setError(errMsg(e)))
      .finally(() => setLoading(false));
  }, [loading, items.length, total, query]);
  useEffect(() => {
    if (cursor >= items.length - 30) loadMore();
  }, [cursor, items.length, loadMore]);

  // Prévias que ficaram prontas depois: atualiza só os caminhos.
  useEffect(() => {
    if (previewTick === 0 || items.every((p) => p.preview_path)) return;
    const t = setTimeout(() => {
      const id = reqId.current;
      api.photos({ ...query, offset: 0, limit: Math.min(3000, Math.max(items.length, PAGE)) })
        .then((p) => {
          if (id !== reqId.current) return;
          const byId = new Map(p.items.map((x) => [x.id, x]));
          setItems((prev) => prev.map((x) => {
            const u = byId.get(x.id);
            return u && (u.thumb_path !== x.thumb_path || u.preview_path !== x.preview_path) ? { ...x, thumb_path: u.thumb_path, preview_path: u.preview_path } : x;
          }));
        })
        .catch(() => {});
    }, 400);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [previewTick, query]);

  const current = items[cursor] ?? null;

  // Pré-carrega as prévias vizinhas para a troca ser imediata.
  useEffect(() => {
    for (const d of [1, 2, -1]) {
      const p = items[cursor + d];
      const u = p && src(p.preview_path);
      if (u) new Image().src = u;
    }
  }, [cursor, items]);

  const move = useCallback((d: number) => {
    setCursor((c) => Math.max(0, Math.min(items.length - 1, c + d)));
  }, [items.length]);

  const apply = useCallback(
    async (field: "rating" | "flag", value: number, opts: { record?: boolean; advance?: boolean; targets?: Map<string, number> } = {}) => {
      // targets: id -> valor; por padrão, a foto atual recebe `value`.
      const targets = opts.targets ?? (current ? new Map([[current.id, value]]) : new Map<string, number>());
      if (targets.size === 0) return;
      const before = new Map<string, number>();
      for (const p of items) if (targets.has(p.id)) before.set(p.id, p[field]);
      setItems((prev) => prev.map((p) => (targets.has(p.id) ? { ...p, [field]: targets.get(p.id)! } : p)));
      if (opts.record !== false) setUndo((u) => [...u.slice(-99), { field, before }]);
      if (opts.advance && auto) move(1);
      try {
        // Agrupa por valor: uma chamada por valor distinto.
        const groups = new Map<number, string[]>();
        for (const [id, v] of targets) groups.set(v, [...(groups.get(v) ?? []), id]);
        for (const [v, ids] of groups) {
          if (field === "rating") await api.setRating(ids, v);
          else await api.setFlag(ids, v as -1 | 0 | 1);
        }
        refreshCounts();
      } catch (e) {
        setError(errMsg(e));
        setItems((prev) => prev.map((p) => (before.has(p.id) ? { ...p, [field]: before.get(p.id)! } : p)));
      }
    },
    [current, items, auto, move, refreshCounts],
  );

  const doUndo = useCallback(() => {
    const last = undo[undo.length - 1];
    if (!last) return;
    setUndo((u) => u.slice(0, -1));
    const idx = items.findIndex((p) => last.before.has(p.id));
    if (idx >= 0) setCursor(idx);
    apply(last.field, 0, { record: false, targets: last.before });
  }, [undo, items, apply]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, select, textarea")) return;
      const k = e.key.toLowerCase();
      if ((e.ctrlKey || e.metaKey) && k === "z") { e.preventDefault(); doUndo(); return; }
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      let handled = true;
      if (k === "arrowright" || k === "arrowdown") move(1);
      else if (k === "arrowleft" || k === "arrowup") move(-1);
      else if (k === "home") setCursor(0);
      else if (k === "end") setCursor(Math.max(0, items.length - 1));
      else if (k === "p") apply("flag", 1, { advance: true });
      else if (k === "x") apply("flag", -1, { advance: true });
      else if (k === "u") apply("flag", 0);
      else if (/^[0-5]$/.test(k)) apply("rating", Number(k), { advance: k !== "0" });
      else if (k === "c") setCompare((c) => (c ? null : current));
      else if (k === "z" || k === " ") setZoom((z) => !z);
      else if (k === "a") setAuto((a) => !a);
      else if (k === "escape") { setZoom(false); setCompare(null); }
      else handled = false;
      if (handled) {
        e.preventDefault();
        // Um botão focado não deve "receber" o espaço/Enter da triagem.
        if (t instanceof HTMLButtonElement) t.blur();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [move, apply, doUndo, current, items.length]);

  // Tira de miniaturas: virtualizada e sempre com a foto atual visível.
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

  const countFor = (f: Filter): number | null => {
    if (!counts) return null;
    return f === "all" ? counts.total : f === "unflagged" ? counts.unflagged : f === "picked" ? counts.picked : f === "rejected" ? counts.rejected : f === "unrated" ? counts.total - counts.rated : null;
  };

  return (
    <div className="flex h-full flex-col bg-[#0b0b0d]">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-edge bg-panel px-3">
        <select className={cx(inputSmCls, "w-56")} value={scope} onChange={(e) => setScope(e.target.value)} aria-label="Fotos a triar">
          <option value="all">Catálogo inteiro</option>
          {events.length ? <optgroup label="Eventos">{events.map((e) => <option key={e.id} value={`event:${e.id}`}>{e.name}</option>)}</optgroup> : null}
          {folders.length ? <optgroup label="Pastas">{folders.map((f) => <option key={f.id} value={`folder:${f.id}`}>{basename(f.path)}</option>)}</optgroup> : null}
        </select>
        <div className="flex flex-wrap items-center gap-1" role="group" aria-label="Filtro">
          {FILTERS.map((f) => {
            const n = countFor(f.id);
            return (
              <button key={f.id} onClick={() => setFilter(f.id)} aria-pressed={filter === f.id}
                className={cx("rounded-md px-2 py-1 text-[11.5px]", filter === f.id ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}>
                {f.label}{n != null ? <span className="tnum ml-1 text-ink-3">{fmtInt(n)}</span> : null}
              </button>
            );
          })}
        </div>
        <div className="ml-auto flex items-center gap-1">
          <ToolBtn on={auto} onClick={() => setAuto((a) => !a)} title="Avançar para a próxima foto depois de marcar (A)">Avançar auto</ToolBtn>
          <ToolBtn on={!!compare} onClick={() => setCompare((c) => (c ? null : current))} title="Comparar com a foto atual fixada à esquerda (C)"><Columns2 size={14} /></ToolBtn>
          <ToolBtn on={zoom} onClick={() => setZoom((z) => !z)} title="Ver a prévia em tamanho real (Z ou espaço)"><ZoomIn size={14} /></ToolBtn>
          <ToolBtn on={false} disabled={!undo.length} onClick={doUndo} title="Desfazer (Ctrl+Z)"><Undo2 size={14} /></ToolBtn>
        </div>
      </div>
      {error ? <p className="border-b border-bad/30 bg-bad/10 px-3 py-1.5 text-[12px] text-bad">{error}</p> : null}

      <div className="flex min-h-0 flex-1">
        {compare && current && compare.id !== current.id ? (
          <>
            <Viewer photo={compare} zoom={zoom} label="Fixada" />
            <div className="w-px bg-edge" />
            <Viewer photo={current} zoom={zoom} label="Atual" />
          </>
        ) : current ? (
          <Viewer photo={current} zoom={zoom} />
        ) : (
          <p className="m-auto text-[13px] text-ink-3">{loading ? "Carregando…" : "Nenhuma foto neste filtro."}</p>
        )}
      </div>

      {current ? (
        <div className="flex h-9 shrink-0 items-center gap-4 border-t border-edge bg-panel px-3 text-[12px]">
          <span className="font-medium text-ink">{current.file_name}</span>
          <span className="tnum text-ink-3">{fmtInt(cursor + 1)} de {fmtInt(total)}</span>
          <Stars value={current.rating} onSet={(r) => apply("rating", r)} />
          <div className="flex items-center gap-1">
            <FlagBtn active={current.flag === 1} kind="pick" onClick={() => apply("flag", current.flag === 1 ? 0 : 1)} />
            <FlagBtn active={current.flag === -1} kind="reject" onClick={() => apply("flag", current.flag === -1 ? 0 : -1)} />
          </div>
          <span className="tnum text-ink-3">
            {[current.iso ? `ISO ${current.iso}` : null, current.exposure_time, current.f_number != null ? `f/${current.f_number}` : null, current.focal_length != null ? `${current.focal_length} mm` : null].filter(Boolean).join(" · ")}
          </span>
        </div>
      ) : null}

      <div ref={stripRef} className="relative h-[92px] shrink-0 overflow-x-auto overflow-y-hidden border-t border-edge bg-panel" onScroll={(e) => setStripLeft(e.currentTarget.scrollLeft)}>
        <div style={{ width: items.length * STRIP_W, height: 1 }} />
        {items.slice(first, last).map((p, k) => {
          const i = first + k;
          const t = src(p.thumb_path);
          return (
            <button key={p.id} onClick={() => setCursor(i)} title={p.file_name}
              style={{ left: i * STRIP_W + 4, width: STRIP_W - 8 }}
              className={cx("absolute top-1.5 flex h-[76px] items-center justify-center overflow-hidden rounded-sm bg-black/40", i === cursor ? "ring-2 ring-accent" : "hover:ring-1 hover:ring-edge-strong", p.flag === -1 && "opacity-35")}>
              {t ? <img src={t} alt="" draggable={false} loading="lazy" decoding="async" className="max-h-full max-w-full object-contain" /> : <span className="text-[10px] text-ink-3">{p.format.toUpperCase()}</span>}
              <Badges photo={p} />
            </button>
          );
        })}
      </div>
      <div className="flex h-6 shrink-0 items-center gap-3 border-t border-edge bg-panel px-3 text-[11px] text-ink-3">
        <span>
          {counts ? `${fmtInt(counts.picked)} selecionadas · ${fmtInt(counts.rejected)} rejeitadas · ${fmtInt(counts.unflagged)} sem marcação` : ""}
        </span>
        <span className="ml-auto">← → navegar · P selecionar · X rejeitar · U limpar · 0–5 estrelas · C comparar · Z zoom · A avançar auto · Ctrl+Z desfazer</span>
      </div>
    </div>
  );
}

function Viewer({ photo, zoom, label }: { photo: PhotoRow; zoom: boolean; label?: string }) {
  const preview = src(photo.preview_path);
  const boxRef = useRef<HTMLDivElement>(null);
  // Ao ampliar, começa pelo centro da imagem.
  useEffect(() => {
    const el = boxRef.current;
    if (zoom && el) requestAnimationFrame(() => el.scrollTo({ left: (el.scrollWidth - el.clientWidth) / 2, top: (el.scrollHeight - el.clientHeight) / 2 }));
  }, [zoom, photo.id]);
  return (
    <div className="relative flex min-w-0 flex-1 flex-col">
      {label ? <span className="absolute top-2 left-2 z-10 rounded bg-black/60 px-1.5 py-0.5 text-[11px] text-ink-2">{label}: {photo.file_name}</span> : null}
      <div ref={boxRef} className={cx("min-h-0 flex-1", zoom ? "overflow-auto" : "flex items-center justify-center p-3")}>
        {preview ? (
          <img key={photo.id} src={preview} alt={photo.file_name} draggable={false} className={zoom ? "max-w-none" : "max-h-full max-w-full object-contain"} />
        ) : (
          <p className="m-auto text-[12.5px] text-ink-3">{photo.missing ? "Arquivo não encontrado no disco." : "Gerando prévia…"}</p>
        )}
      </div>
      <div className="pointer-events-none absolute top-2 right-2 flex gap-1">
        {photo.flag === 1 ? <span className="rounded bg-ok/80 px-1.5 py-0.5 text-[11px] font-medium text-white">Selecionada</span> : null}
        {photo.flag === -1 ? <span className="rounded bg-bad/80 px-1.5 py-0.5 text-[11px] font-medium text-white">Rejeitada</span> : null}
      </div>
    </div>
  );
}

export function Badges({ photo }: { photo: PhotoRow }) {
  if (!photo.rating && !photo.flag) return null;
  return (
    <span className="pointer-events-none absolute right-0.5 bottom-0.5 left-0.5 flex items-center justify-between">
      <span className="rounded-sm bg-black/70 px-0.5 text-[9.5px] leading-tight text-warn">{photo.rating ? "★".repeat(photo.rating) : ""}</span>
      {photo.flag === 1 ? <Check size={12} className="rounded-sm bg-ok p-px text-white" aria-label="Selecionada" /> : null}
      {photo.flag === -1 ? <X size={12} className="rounded-sm bg-bad p-px text-white" aria-label="Rejeitada" /> : null}
    </span>
  );
}

function Stars({ value, onSet }: { value: number; onSet: (r: number) => void }) {
  return (
    <div className="flex items-center" role="group" aria-label={`Nota: ${value} de 5`}>
      {[1, 2, 3, 4, 5].map((n) => (
        <button key={n} onClick={() => onSet(value === n ? 0 : n)} title={`${n} estrela${n > 1 ? "s" : ""} (${n})`} aria-label={`${n} estrelas`} className="p-0.5">
          <Star size={14} className={n <= value ? "fill-warn text-warn" : "text-ink-3"} />
        </button>
      ))}
    </div>
  );
}

function FlagBtn({ active, kind, onClick }: { active: boolean; kind: "pick" | "reject"; onClick: () => void }) {
  const pick = kind === "pick";
  return (
    <button onClick={onClick} aria-pressed={active} title={pick ? "Selecionar (P)" : "Rejeitar (X)"}
      className={cx("flex items-center gap-1 rounded-md px-2 py-0.5 text-[11.5px]", active ? (pick ? "bg-ok/80 text-white" : "bg-bad/80 text-white") : "text-ink-2 hover:bg-panel-3")}>
      {pick ? <Check size={13} /> : <X size={13} />}
      {pick ? "Selecionar" : "Rejeitar"}
    </button>
  );
}

function ToolBtn({ on, children, ...props }: { on: boolean; children: React.ReactNode } & React.ComponentProps<"button">) {
  return (
    <button {...props} aria-pressed={on}
      className={cx("flex h-7 items-center gap-1 rounded-md px-2 text-[11.5px] disabled:opacity-40", on ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}>
      {children}
    </button>
  );
}
