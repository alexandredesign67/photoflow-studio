import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { AlertTriangle, CalendarPlus, Copy, Download, Folder, FolderSearch, Images, Search } from "lucide-react";
import { api, errMsg, type EventRow, type FolderRow, type PhotoQuery, type PhotoRow } from "../lib/api";
import { Button, PanelTitle, cx, inputCls, inputSmCls } from "../components/ui";
import { basename, fmtBytes, fmtCapture, fmtInt } from "../lib/format";

type Source = { kind: "all" } | { kind: "folder"; id: string } | { kind: "event"; id: string } | { kind: "duplicates" };
const PAGE = 200;
const ROW_H = 28;

export function Library({ revision, onImport, onChanged }: { revision: number; onImport: () => void; onChanged: () => void }) {
  const [folders, setFolders] = useState<FolderRow[]>([]);
  const [events, setEvents] = useState<EventRow[]>([]);
  const [source, setSource] = useState<Source>({ kind: "all" });
  const [search, setSearch] = useState("");
  const [debounced, setDebounced] = useState("");
  const [sort, setSort] = useState<NonNullable<PhotoQuery["sort"]>>("capture");
  const [items, setItems] = useState<PhotoRow[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [cursor, setCursor] = useState(0);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [panels, setPanels] = useState(true);
  const [newEvent, setNewEvent] = useState(false);
  const listRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewH, setViewH] = useState(600);
  const reqId = useRef(0);

  useEffect(() => {
    const t = setTimeout(() => setDebounced(search.trim()), 250);
    return () => clearTimeout(t);
  }, [search]);

  const loadSide = useCallback(() => {
    Promise.all([api.folders(), api.events()])
      .then(([f, e]) => {
        setFolders(f);
        setEvents(e);
      })
      .catch((e) => setError(errMsg(e)));
  }, []);
  useEffect(loadSide, [loadSide, revision]);

  const query = useMemo<PhotoQuery>(
    () => ({
      folderId: source.kind === "folder" ? source.id : undefined,
      eventId: source.kind === "event" ? source.id : undefined,
      onlyDuplicates: source.kind === "duplicates" || undefined,
      search: debounced || undefined,
      sort,
    }),
    [source, debounced, sort],
  );

  // Primeira página sempre que a consulta (ou o catálogo) muda.
  useEffect(() => {
    const id = ++reqId.current;
    setLoading(true);
    api
      .photos({ ...query, offset: 0, limit: PAGE })
      .then((p) => {
        if (id !== reqId.current) return;
        setItems(p.items);
        setTotal(p.total);
        setCursor(0);
        setSelected(new Set());
        setError(null);
        listRef.current?.scrollTo({ top: 0 });
      })
      .catch((e) => id === reqId.current && setError(errMsg(e)))
      .finally(() => id === reqId.current && setLoading(false));
  }, [query, revision]);

  const loadMore = useCallback(() => {
    if (loading || items.length >= total) return;
    const id = reqId.current;
    setLoading(true);
    api
      .photos({ ...query, offset: items.length, limit: PAGE })
      .then((p) => id === reqId.current && setItems((prev) => [...prev, ...p.items]))
      .catch((e) => setError(errMsg(e)))
      .finally(() => setLoading(false));
  }, [loading, items.length, total, query]);

  // Lista virtualizada: só as linhas visíveis vão para o DOM.
  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setViewH(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const first = Math.max(0, Math.floor(scrollTop / ROW_H) - 10);
  const last = Math.min(items.length, Math.ceil((scrollTop + viewH) / ROW_H) + 10);
  useEffect(() => {
    if (last >= items.length - 20) loadMore();
  }, [last, items.length, loadMore]);

  const current = items[cursor] ?? null;

  function select(i: number, e?: { shiftKey?: boolean; metaKey?: boolean; ctrlKey?: boolean }) {
    const row = items[i];
    if (!row) return;
    setSelected((prev) => {
      if (e?.shiftKey) {
        const [a, b] = [Math.min(cursor, i), Math.max(cursor, i)];
        const next = new Set(prev);
        for (let k = a; k <= b; k++) next.add(items[k].id);
        return next;
      }
      if (e?.metaKey || e?.ctrlKey) {
        const next = new Set(prev);
        if (next.has(row.id)) next.delete(row.id);
        else next.add(row.id);
        return next;
      }
      return new Set([row.id]);
    });
    setCursor(i);
  }

  function ensureVisible(i: number) {
    const el = listRef.current;
    if (!el) return;
    const top = i * ROW_H;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + ROW_H > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW_H - el.clientHeight;
  }

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const t = e.target as HTMLElement;
      if (t.tagName === "INPUT" || t.tagName === "SELECT" || t.tagName === "TEXTAREA" || document.querySelector("[role=dialog]")) return;
      if (e.key === "Tab") {
        e.preventDefault();
        setPanels((p) => !p);
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const i = Math.max(0, Math.min(items.length - 1, cursor + (e.key === "ArrowDown" ? 1 : -1)));
        select(i, e);
        ensureVisible(i);
      } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        setSelected(new Set(items.map((p) => p.id)));
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  async function assign(eventId: string | null) {
    try {
      await api.assignEvent([...selected], eventId);
      onChanged();
    } catch (e) {
      setError(errMsg(e));
    }
  }

  const title =
    source.kind === "all"
      ? "Todas as fotografias"
      : source.kind === "duplicates"
        ? "Duplicatas"
        : source.kind === "folder"
          ? (folders.find((f) => f.id === source.id)?.path ?? "Pasta")
          : (events.find((e) => e.id === source.id)?.name ?? "Evento");

  if (!folders.length && !loading && total === 0 && source.kind === "all" && !debounced) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 text-center">
        <Images size={36} className="text-ink-3" />
        <p className="text-[14px] font-medium">O catálogo está vazio</p>
        <p className="max-w-sm text-[12.5px] text-ink-3">Importe um cartão ou uma pasta. Você pode apenas referenciar os arquivos onde estão ou copiá-los, com verificação, para a biblioteca.</p>
        <Button variant="primary" onClick={onImport}>
          <Download size={14} /> Importar fotos
        </Button>
      </div>
    );
  }

  return (
    <div className="flex h-full">
      {panels ? (
        <aside className="flex w-60 shrink-0 flex-col overflow-auto border-r border-edge bg-panel">
          <div className="p-2">
            <Button variant="primary" className="w-full" onClick={onImport}>
              <Download size={14} /> Importar…
            </Button>
          </div>
          <PanelTitle>Catálogo</PanelTitle>
          <SideItem active={source.kind === "all"} onClick={() => setSource({ kind: "all" })} icon={<Images size={14} />} label="Todas as fotografias" />
          <SideItem active={source.kind === "duplicates"} onClick={() => setSource({ kind: "duplicates" })} icon={<Copy size={14} />} label="Duplicatas" />
          <PanelTitle>Pastas</PanelTitle>
          {folders.map((f) => (
            <SideItem
              key={f.id}
              active={source.kind === "folder" && source.id === f.id}
              onClick={() => setSource({ kind: "folder", id: f.id })}
              icon={<Folder size={14} />}
              label={basename(f.path)}
              title={f.path}
              count={f.photo_count}
              warn={f.missing_count > 0 ? `${f.missing_count} ausente(s)` : undefined}
            />
          ))}
          <PanelTitle action={<button className="text-ink-3 hover:text-ink" title="Novo evento" aria-label="Novo evento" onClick={() => setNewEvent(true)}><CalendarPlus size={14} /></button>}>Eventos</PanelTitle>
          {events.length === 0 ? <p className="px-3 pb-2 text-[11.5px] text-ink-3">Nenhum evento.</p> : null}
          {events.map((e) => (
            <SideItem
              key={e.id}
              active={source.kind === "event" && source.id === e.id}
              onClick={() => setSource({ kind: "event", id: e.id })}
              icon={<CalendarPlus size={14} />}
              label={e.name}
              title={[e.name, e.event_date, e.location].filter(Boolean).join(" · ")}
              count={e.photo_count}
            />
          ))}
        </aside>
      ) : null}

      <section className="flex min-w-0 flex-1 flex-col">
        <div className="flex h-10 shrink-0 items-center gap-2 border-b border-edge px-3">
          <h2 className="min-w-0 truncate text-[13px] font-medium" title={title}>{title}</h2>
          <span className="tnum text-[11.5px] text-ink-3">{fmtInt(total)} fotos</span>
          <div className="ml-auto flex items-center gap-2">
            {selected.size > 1 ? <span className="tnum text-[11.5px] text-ink-2">{fmtInt(selected.size)} selecionadas</span> : null}
            {selected.size > 0 && events.length > 0 ? (
              <select
                className={cx(inputSmCls, "w-44")}
                value=""
                onChange={(e) => assign(e.target.value === "__none" ? null : e.target.value)}
                aria-label="Atribuir evento"
              >
                <option value="" disabled>Atribuir evento…</option>
                {events.map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
                <option value="__none">Remover do evento</option>
              </select>
            ) : null}
            <div className="relative">
              <Search size={13} className="pointer-events-none absolute top-1/2 left-2 -translate-y-1/2 text-ink-3" />
              <input className={cx(inputSmCls, "w-56 pl-7")} placeholder="Nome, câmera, lente…" value={search} onChange={(e) => setSearch(e.target.value)} />
            </div>
            <select className={cx(inputSmCls, "w-40")} value={sort} onChange={(e) => setSort(e.target.value as typeof sort)} aria-label="Ordenar">
              <option value="capture">Data de captura</option>
              <option value="name">Nome do arquivo</option>
              <option value="imported">Importação</option>
              <option value="size">Tamanho</option>
            </select>
          </div>
        </div>
        {error ? <p className="border-b border-bad/30 bg-bad/10 px-3 py-1.5 text-[12px] text-bad">{error}</p> : null}

        <div className="grid shrink-0 grid-cols-[minmax(0,2.2fr)_70px_150px_minmax(0,1.4fr)_70px_80px_70px_80px] gap-2 border-b border-edge bg-panel px-3 py-1.5 text-[11px] text-ink-3">
          <span>Arquivo</span><span>Formato</span><span>Captura</span><span>Câmera</span><span className="text-right">ISO</span><span className="text-right">Exposição</span><span className="text-right">f/</span><span className="text-right">Tamanho</span>
        </div>
        <div ref={listRef} className="relative min-h-0 flex-1 overflow-auto" onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}>
          <div style={{ height: items.length * ROW_H }} />
          {items.slice(first, last).map((p, k) => {
            const i = first + k;
            const sel = selected.has(p.id);
            return (
              <div
                key={p.id}
                onMouseDown={(e) => select(i, e)}
                onDoubleClick={() => revealItemInDir(p.abs_path).catch((e) => setError(errMsg(e)))}
                style={{ top: i * ROW_H, height: ROW_H }}
                className={cx(
                  "absolute inset-x-0 grid cursor-default grid-cols-[minmax(0,2.2fr)_70px_150px_minmax(0,1.4fr)_70px_80px_70px_80px] items-center gap-2 px-3 text-[12px]",
                  sel ? "bg-accent/20" : i % 2 ? "bg-panel/40" : "",
                  i === cursor && "outline -outline-offset-1 outline-accent/60",
                  p.missing && "text-ink-3",
                )}
              >
                <span className="flex min-w-0 items-center gap-1.5 truncate" title={p.abs_path}>
                  {p.missing ? <AlertTriangle size={12} className="shrink-0 text-warn" aria-label="Arquivo ausente" /> : null}
                  {p.file_name}
                </span>
                <span className={cx("text-[11px]", p.is_raw ? "text-accent" : "text-ink-2")}>{p.format.toUpperCase()}</span>
                <span className="tnum text-ink-2">{fmtCapture(p.capture_time)}</span>
                <span className="truncate text-ink-2">{p.camera_model ?? "—"}</span>
                <span className="tnum text-right text-ink-2">{p.iso ?? "—"}</span>
                <span className="tnum text-right text-ink-2">{p.exposure_time ?? "—"}</span>
                <span className="tnum text-right text-ink-2">{p.f_number != null ? p.f_number.toFixed(1).replace(".", ",") : "—"}</span>
                <span className="tnum text-right text-ink-2">{fmtBytes(p.size_bytes)}</span>
              </div>
            );
          })}
          {!loading && items.length === 0 ? <p className="absolute inset-x-0 top-10 text-center text-ink-3">Nenhuma fotografia encontrada.</p> : null}
        </div>
        <div className="flex h-6 shrink-0 items-center gap-3 border-t border-edge bg-panel px-3 text-[11px] text-ink-3">
          <span>{loading ? "Carregando…" : `${fmtInt(items.length)} de ${fmtInt(total)} carregadas`}</span>
          <span className="ml-auto">Tab: painéis · ↑↓: navegar · Shift/Ctrl: seleção · duplo clique: mostrar no disco</span>
        </div>
      </section>

      {panels ? <InfoPanel photo={current} events={events} onReveal={(p) => revealItemInDir(p).catch((e) => setError(errMsg(e)))} /> : null}

      {newEvent ? (
        <NewEventDialog
          onClose={() => setNewEvent(false)}
          onCreated={() => {
            setNewEvent(false);
            loadSide();
          }}
        />
      ) : null}
    </div>
  );
}

function SideItem({ active, onClick, icon, label, title, count, warn }: { active: boolean; onClick: () => void; icon: React.ReactNode; label: string; title?: string; count?: number; warn?: string }) {
  return (
    <button
      onClick={onClick}
      title={title ?? label}
      className={cx("mx-1.5 flex items-center gap-2 rounded-md px-2 py-1 text-left text-[12.5px]", active ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}
    >
      <span className="text-ink-3">{icon}</span>
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {warn ? <AlertTriangle size={12} className="text-warn" aria-label={warn} /> : null}
      {count != null ? <span className="tnum text-[11px] text-ink-3">{fmtInt(count)}</span> : null}
    </button>
  );
}

function InfoPanel({ photo, events, onReveal }: { photo: PhotoRow | null; events: EventRow[]; onReveal: (path: string) => void }) {
  return (
    <aside className="w-72 shrink-0 overflow-auto border-l border-edge bg-panel">
      <PanelTitle>Informações</PanelTitle>
      {photo ? (
        <div className="px-3 pb-4 text-[12px]">
          <p className="mb-1 font-medium break-all">{photo.file_name}</p>
          {photo.missing ? (
            <p className="mb-2 flex items-center gap-1.5 rounded-md bg-warn/10 px-2 py-1 text-[11.5px] text-warn"><AlertTriangle size={12} /> Arquivo não encontrado no disco</p>
          ) : null}
          <p className="mb-3 text-[11px] text-ink-3">A pré-visualização das imagens chega na Fase 2, junto com o motor RAW.</p>
          <dl className="space-y-1.5">
            {[
              ["Formato", `${photo.format.toUpperCase()}${photo.is_raw ? " (RAW)" : ""}`],
              ["Dimensões", photo.width && photo.height ? `${photo.width} × ${photo.height}` : "—"],
              ["Tamanho", fmtBytes(photo.size_bytes)],
              ["Captura", fmtCapture(photo.capture_time)],
              ["Câmera", photo.camera_model ?? "—"],
              ["Lente", photo.lens ?? "—"],
              ["ISO", photo.iso ?? "—"],
              ["Exposição", photo.exposure_time ?? "—"],
              ["Abertura", photo.f_number != null ? `f/${photo.f_number}` : "—"],
              ["Distância focal", photo.focal_length != null ? `${photo.focal_length} mm` : "—"],
              ["Evento", events.find((e) => e.id === photo.event_id)?.name ?? "—"],
            ].map(([k, v]) => (
              <div key={k as string} className="flex justify-between gap-3">
                <dt className="text-ink-3">{k}</dt>
                <dd className="tnum truncate text-right" title={String(v)}>{v}</dd>
              </div>
            ))}
          </dl>
          {photo.format === "cr3" && !photo.capture_time ? (
            <p className="mt-3 text-[11px] text-ink-3">Metadados de CR3 serão lidos pelo LibRaw na Fase 2. Nada é inventado até lá.</p>
          ) : null}
          <div className="mt-3 border-t border-edge pt-3">
            <p className="mb-1 text-[11px] text-ink-3">Local</p>
            <p className="font-mono text-[10.5px] break-all text-ink-2">{photo.abs_path}</p>
            <p className="mt-2 mb-1 text-[11px] text-ink-3">BLAKE3</p>
            <p className="font-mono text-[10.5px] break-all text-ink-2">{photo.content_hash}</p>
            <Button className="mt-3 w-full" disabled={photo.missing} onClick={() => onReveal(photo.abs_path)}>
              <FolderSearch size={14} /> Mostrar no disco
            </Button>
          </div>
        </div>
      ) : (
        <p className="px-3 text-[12px] text-ink-3">Selecione uma fotografia.</p>
      )}
    </aside>
  );
}

function NewEventDialog({ onClose, onCreated }: { onClose: () => void; onCreated: () => void }) {
  const [name, setName] = useState("");
  const [date, setDate] = useState("");
  const [location, setLocation] = useState("");
  const [error, setError] = useState<string | null>(null);
  return (
    <Modal title="Novo evento" onClose={onClose}>
      <form
        className="flex flex-col gap-3"
        onSubmit={async (e) => {
          e.preventDefault();
          try {
            await api.createEvent(name.trim(), date || null, location.trim());
            onCreated();
          } catch (err) {
            setError(errMsg(err));
          }
        }}
      >
        <label className="flex flex-col gap-1 text-[12px] text-ink-2">Nome<input autoFocus required className={inputCls} value={name} onChange={(e) => setName(e.target.value)} /></label>
        <label className="flex flex-col gap-1 text-[12px] text-ink-2">Data<input type="date" className={inputCls} value={date} onChange={(e) => setDate(e.target.value)} /></label>
        <label className="flex flex-col gap-1 text-[12px] text-ink-2">Local<input className={inputCls} value={location} onChange={(e) => setLocation(e.target.value)} /></label>
        {error ? <p className="text-[12px] text-bad">{error}</p> : null}
        <div className="flex justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>Cancelar</Button>
          <Button type="submit" variant="primary" disabled={!name.trim()}>Criar</Button>
        </div>
      </form>
    </Modal>
  );
}

export function Modal({ title, children, onClose, width = 420 }: { title: string; children: React.ReactNode; onClose?: () => void; width?: number }) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose?.();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/55" onMouseDown={(e) => e.target === e.currentTarget && onClose?.()}>
      <div role="dialog" aria-modal="true" aria-label={title} className="max-h-[90vh] overflow-auto rounded-xl border border-edge-strong bg-panel-2 p-5 shadow-2xl" style={{ width }}>
        <h2 className="mb-4 text-[14px] font-semibold">{title}</h2>
        {children}
      </div>
    </div>
  );
}
