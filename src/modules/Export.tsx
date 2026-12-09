import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { FolderOpen, Pause, Play, Plus, Trash2, X } from "lucide-react";
import {
  api, errMsg, STAGE_NAMES, type EventRow, type ExportConfig, type ExportJob, type ExportProfile, type ExportProgress, type ExportSettings, type FolderRow, type PhotoQuery,
} from "../lib/api";
import { Button, Field, PanelTitle, cx, inputCls, inputSmCls } from "../components/ui";
import { basename, fmtInt } from "../lib/format";

type Which = "picked" | "not_rejected" | "all" | "r1" | "r3" | "r5";
const WHICH: Array<{ id: Which; label: string }> = [
  { id: "picked", label: "Selecionadas" },
  { id: "not_rejected", label: "Todas, menos rejeitadas" },
  { id: "all", label: "Todas" },
  { id: "r1", label: "★ 1 ou mais" },
  { id: "r3", label: "★ 3 ou mais" },
  { id: "r5", label: "★ 5" },
];
const POSITIONS = ["top_left", "top", "top_right", "left", "center", "right", "bottom_left", "bottom", "bottom_right"];
const POS_LABEL: Record<string, string> = {
  top_left: "Superior esquerdo", top: "Superior", top_right: "Superior direito", left: "Esquerda", center: "Centro", right: "Direita",
  bottom_left: "Inferior esquerdo", bottom: "Inferior", bottom_right: "Inferior direito",
};
const TOKENS = ["{original}", "{seq}", "{date}", "{time}", "{event}", "{camera}", "{rating}"];
const STATUS: Record<ExportJob["status"], string> = {
  queued: "Na fila", running: "Exportando", paused: "Pausado", completed: "Concluído", failed: "Concluído com falhas", cancelled: "Cancelado", interrupted: "Interrompido",
};
const NEW_SETTINGS: ExportSettings = {
  format: "jpeg", quality: 90, resize: { mode: "long_edge", pixels: 2048 }, allow_upscale: false, watermark: false, color_space: "sRGB",
  metadata: { exif: true, iptc: true, xmp: true, strip_gps: true }, rename: "{original}",
  dpi: 72, sharpen: { target: "screen", amount: "standard" }, max_kb: null,
};
const MODE_LABEL = { long_edge: "Aresta longa", short_edge: "Aresta curta", width: "Largura", height: "Altura" } as const;
const TARGET_LABEL = { screen: "Tela", matte: "Papel fosco", glossy: "Papel brilhante" } as const;
const AMOUNT_LABEL = { low: "Baixa", standard: "Padrão", high: "Alta" } as const;
const DEST_KEY = "pf.export.dest";

function whichQuery(w: Which): Partial<PhotoQuery> {
  switch (w) {
    case "picked": return { flag: 1 };
    case "not_rejected": return { excludeRejected: true };
    case "all": return {};
    default: return { minRating: Number(w.slice(1)) };
  }
}

function exampleName(pattern: string) {
  const sample: Record<string, string> = {
    "{original}": "IMG_4821", "{seq}": "0001", "{date}": "2026-11-15", "{time}": "083102", "{event}": "Final Sub-15", "{camera}": "Canon EOS 250D", "{rating}": "4",
  };
  return (pattern || "{original}").split(/(\{[a-z]+\})/).map((t) => sample[t] ?? t).join("") + ".jpg";
}

export function Export({ revision }: { revision: number }) {
  const [profiles, setProfiles] = useState<ExportProfile[]>([]);
  const [sel, setSel] = useState<string | null>(null);
  const [draft, setDraft] = useState<{ id: string | null; name: string; settings: ExportSettings } | null>(null);
  const [folders, setFolders] = useState<FolderRow[]>([]);
  const [events, setEvents] = useState<EventRow[]>([]);
  const [scope, setScope] = useState("all");
  const [which, setWhich] = useState<Which>("picked");
  const [count, setCount] = useState<number | null>(null);
  const [firstPhoto, setFirstPhoto] = useState<string | null>(null);
  const [dest, setDest] = useState(() => localStorage.getItem(DEST_KEY) ?? "");
  const [skip, setSkip] = useState(true);
  const [config, setConfig] = useState<ExportConfig | null>(null);
  const [configDirty, setConfigDirty] = useState(false);
  const [wmUrl, setWmUrl] = useState<string | null>(null);
  const [wmErr, setWmErr] = useState<string | null>(null);
  const [jobs, setJobs] = useState<ExportJob[]>([]);
  const [live, setLive] = useState<Record<string, ExportProgress>>({});
  const [errors, setErrors] = useState<{ job: string; list: [string, string][] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);

  const fail = useCallback((e: unknown) => setError(errMsg(e)), []);
  const loadJobs = useCallback(() => { api.exportJobs().then(setJobs).catch(fail); }, [fail]);

  useEffect(() => {
    Promise.all([api.exportProfiles(), api.folders(), api.events(), api.exportConfig()])
      .then(([p, f, e, c]) => {
        setProfiles(p);
        setSel((s) => s ?? p[0]?.id ?? null);
        setFolders(f);
        setEvents(e);
        setConfig(c);
        setConfigDirty(false);
      })
      .catch(fail);
    loadJobs();
  }, [revision, fail, loadJobs]);

  useEffect(() => {
    const subs = [
      listen<ExportProgress>("export://progress", (e) => {
        setLive((l) => ({ ...l, [e.payload.job_id]: e.payload }));
        if (e.payload.status !== "running") loadJobs();
      }),
      listen("export://idle", () => loadJobs()),
      listen<string>("export://failed", (e) => { setError(e.payload); loadJobs(); }),
    ];
    return () => subs.forEach((p) => p.then((un) => un()));
  }, [loadJobs]);

  const profile = profiles.find((p) => p.id === sel) ?? null;
  useEffect(() => {
    if (profile) setDraft({ id: profile.id, name: profile.name, settings: structuredClone(profile.settings) });
  }, [profile]);

  const query = useMemo<PhotoQuery>(() => {
    const [kind, id] = scope.split(":");
    return { folderId: kind === "folder" ? id : undefined, eventId: kind === "event" ? id : undefined, sort: "capture", ...whichQuery(which) };
  }, [scope, which]);
  useEffect(() => {
    setCount(null);
    api.photos({ ...query, offset: 0, limit: 1 })
      .then((p) => { setCount(p.total); setFirstPhoto(p.items[0]?.id ?? null); })
      .catch(fail);
  }, [query, revision, fail]);

  // Prévia da marca d'água sobre a primeira foto do que será exportado.
  const wmKey = config ? JSON.stringify(config.watermark) : "";
  const urlRef = useRef<string | null>(null);
  useEffect(() => {
    if (!config || !firstPhoto) return;
    const t = setTimeout(() => {
      api.watermarkPreview(firstPhoto, config.watermark)
        .then((b) => {
          const u = URL.createObjectURL(b);
          if (urlRef.current) URL.revokeObjectURL(urlRef.current);
          urlRef.current = u;
          setWmUrl(u);
          setWmErr(null);
        })
        .catch((e) => { setWmUrl(null); setWmErr(errMsg(e)); });
    }, 250);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wmKey, firstPhoto]);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 3000);
    return () => clearTimeout(t);
  }, [notice]);

  const setS = (patch: Partial<ExportSettings>) => setDraft((d) => (d ? { ...d, settings: { ...d.settings, ...patch } } : d));
  const dirty = !!draft && (!profile || draft.name !== profile.name || JSON.stringify(draft.settings) !== JSON.stringify(profile.settings));

  const saveProfile = async () => {
    if (!draft) return;
    try {
      const id = await api.saveExportProfile(draft.id, draft.name, draft.settings);
      const list = await api.exportProfiles();
      setProfiles(list);
      setSel(id);
      setNotice("Perfil salvo");
    } catch (e) { fail(e); }
  };
  const removeProfile = async () => {
    if (!profile) return;
    try {
      await api.deleteExportProfile(profile.id);
      const list = await api.exportProfiles();
      setProfiles(list);
      setSel(list[0]?.id ?? null);
    } catch (e) { fail(e); }
  };

  const saveConfig = async (c = config) => {
    if (!c) return;
    try { await api.setExportConfig(c); setConfigDirty(false); setNotice("Marca d'água e autoria salvas"); } catch (e) { fail(e); }
  };
  const setWm = (patch: Partial<ExportConfig["watermark"]>) => { setConfig((c) => (c ? { ...c, watermark: { ...c.watermark, ...patch } } : c)); setConfigDirty(true); };
  const setId = (patch: Partial<ExportConfig["identity"]>) => { setConfig((c) => (c ? { ...c, identity: { ...c.identity, ...patch } } : c)); setConfigDirty(true); };
  const pickWatermark = async () => {
    const p = await open({ multiple: false, directory: false, title: "Marca d'água (PNG com fundo transparente)", filters: [{ name: "Imagem", extensions: ["png"] }] });
    if (typeof p === "string") setWm({ path: p });
  };
  const pickDest = async () => {
    const p = await open({ directory: true, multiple: false, title: "Pasta de destino" });
    if (typeof p === "string") { setDest(p); localStorage.setItem(DEST_KEY, p); }
  };

  const start = async () => {
    if (!profile || !dest) return;
    setStarting(true);
    setError(null);
    try {
      if (dirty) throw new Error("Salve as alterações do perfil antes de exportar.");
      if (configDirty) await api.setExportConfig(config!);
      setConfigDirty(false);
      const ids = await api.photoIds(query);
      if (!ids.length) throw new Error("Nenhuma foto neste filtro.");
      await api.startExport(profile.id, ids, dest, skip);
      setNotice(`${fmtInt(ids.length)} fotos na fila`);
      loadJobs();
    } catch (e) { fail(e); } finally { setStarting(false); }
  };

  const act = async (fn: () => Promise<unknown>) => { try { await fn(); loadJobs(); } catch (e) { fail(e); } };
  const s = draft?.settings;

  return (
    <div className="flex h-full min-h-0">
      {/* Perfis */}
      <aside className="flex w-80 shrink-0 flex-col overflow-auto border-r border-edge bg-panel">
        <PanelTitle action={
          <button className="rounded p-0.5 text-ink-3 hover:bg-panel-3 hover:text-ink" title="Novo perfil" aria-label="Novo perfil"
            onClick={() => { setSel(null); setDraft({ id: null, name: "Novo perfil", settings: structuredClone(NEW_SETTINGS) }); }}>
            <Plus size={14} />
          </button>
        }>Perfis de exportação</PanelTitle>
        <div className="flex flex-col pb-2">
          {profiles.map((p) => (
            <button key={p.id} onClick={() => setSel(p.id)}
              className={cx("mx-1.5 flex items-center gap-2 rounded-md px-2 py-1 text-left text-[12.5px]", sel === p.id ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-2 hover:text-ink")}>
              <span className="min-w-0 flex-1 truncate">{p.name}</span>
              {p.builtin ? <span className="text-[10px] text-ink-3">padrão</span> : null}
            </button>
          ))}
        </div>
        {draft && s ? (
          <div className="flex flex-col gap-3 border-t border-edge px-3 py-3">
            <Field label="Nome"><input className={inputCls} value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} /></Field>
            <Section title="Dimensionamento">
              <label className="flex items-center gap-2 text-[12px] text-ink-2">
                <input type="checkbox" checked={!!s.resize}
                  onChange={(e) => setS({ resize: e.target.checked ? { mode: "long_edge", pixels: 2048 } : null })} /> Redimensionar para ajustar
              </label>
              {s.resize ? (
                <>
                  <div className="flex items-center gap-1">
                    <select className={cx(inputSmCls, "flex-1")} value={s.resize.mode} aria-label="Ajustar por"
                      onChange={(e) => setS({ resize: { ...s.resize!, mode: e.target.value as keyof typeof MODE_LABEL } })}>
                      {Object.entries(MODE_LABEL).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                    </select>
                    <input className={cx(inputSmCls, "w-20 text-right")} type="number" min={16} max={20000} value={s.resize.pixels}
                      onChange={(e) => setS({ resize: { ...s.resize!, pixels: Number(e.target.value) } })} aria-label="Pixels" />
                    <span className="text-[11.5px] text-ink-3">px</span>
                  </div>
                  <label className="flex items-center gap-2 text-[12px] text-ink-2">
                    <input type="checkbox" checked={!s.allow_upscale} onChange={(e) => setS({ allow_upscale: !e.target.checked })} /> Não ampliar
                  </label>
                </>
              ) : <span className="text-[11.5px] text-ink-3">Resolução total do sensor.</span>}
              <div className="flex items-center gap-1 text-[12px] text-ink-2">
                Resolução
                <input className={cx(inputSmCls, "w-16 text-right")} type="number" min={1} max={3000} value={s.dpi}
                  onChange={(e) => setS({ dpi: Number(e.target.value) })} aria-label="Resolução em pixels por polegada" />
                <span className="text-[11.5px] text-ink-3">pixels por polegada</span>
              </div>
            </Section>
            <Section title="Nitidez da saída">
              <label className="flex items-center gap-2 text-[12px] text-ink-2">
                <input type="checkbox" checked={!!s.sharpen} onChange={(e) => setS({ sharpen: e.target.checked ? { target: "screen", amount: "standard" } : null })} /> Nitidez para
              </label>
              <div className="flex gap-1">
                <select className={cx(inputSmCls, "flex-1")} disabled={!s.sharpen} value={s.sharpen?.target ?? "screen"} aria-label="Nitidez para"
                  onChange={(e) => setS({ sharpen: { ...s.sharpen!, target: e.target.value as keyof typeof TARGET_LABEL } })}>
                  {Object.entries(TARGET_LABEL).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                </select>
                <select className={cx(inputSmCls, "w-24")} disabled={!s.sharpen} value={s.sharpen?.amount ?? "standard"} aria-label="Intensidade"
                  onChange={(e) => setS({ sharpen: { ...s.sharpen!, amount: e.target.value as keyof typeof AMOUNT_LABEL } })}>
                  {Object.entries(AMOUNT_LABEL).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                </select>
              </div>
            </Section>
            <Section title="Arquivo">
              <div className="flex items-center gap-2 text-[12px] text-ink-2">
                <span className="w-16">Formato</span>
                <select className={cx(inputSmCls, "flex-1")} value="jpeg" disabled aria-label="Formato"><option value="jpeg">JPEG</option></select>
              </div>
              <div className="flex items-center gap-2 text-[12px] text-ink-2">
                <span className="w-16">Qualidade</span>
                <input className="flex-1" type="range" min={10} max={100} value={s.quality} onChange={(e) => setS({ quality: Number(e.target.value) })} aria-label="Qualidade JPEG" />
                <input className={cx(inputSmCls, "w-16 text-right")} type="number" min={10} max={100} value={s.quality} onChange={(e) => setS({ quality: Number(e.target.value) })} aria-label="Qualidade (número)" />
              </div>
              <div className="flex items-center gap-2 text-[12px] text-ink-2">
                <label className="flex flex-1 items-center gap-2">
                  <input type="checkbox" checked={s.max_kb != null} onChange={(e) => setS({ max_kb: e.target.checked ? 500 : null })} /> Limitar tamanho do arquivo a
                </label>
                <input className={cx(inputSmCls, "w-16 text-right")} type="number" min={10} disabled={s.max_kb == null} value={s.max_kb ?? 500}
                  onChange={(e) => setS({ max_kb: Number(e.target.value) })} aria-label="Limite em K" />
                <span className="text-[11.5px] text-ink-3">K</span>
              </div>
              <div className="flex items-center gap-2 text-[12px] text-ink-2">
                <span className="w-16">Cor</span>
                <select className={cx(inputSmCls, "flex-1")} value="sRGB" disabled aria-label="Espaço de cor"><option value="sRGB">sRGB · 8 bits</option></select>
              </div>
            </Section>
            <label className="flex items-center gap-2 text-[12px] text-ink-2">
              <input type="checkbox" checked={s.watermark} onChange={(e) => setS({ watermark: e.target.checked })} /> Aplicar marca d'água
            </label>
            <div className="flex flex-col gap-1">
              <span className="text-[12px] text-ink-2">Metadados</span>
              {([["exif", "Câmera, lente, exposição e data (EXIF)"], ["iptc", "Autor e direitos autorais"], ["xmp", "Estrelas e evento"]] as const).map(([k, label]) => (
                <label key={k} className="flex items-center gap-2 text-[12px] text-ink-2">
                  <input type="checkbox" checked={s.metadata[k]} onChange={(e) => setS({ metadata: { ...s.metadata, [k]: e.target.checked } })} /> {label}
                </label>
              ))}
              <span className="text-[11px] text-ink-3">Localização (GPS) nunca é gravada.</span>
            </div>
            <Field label="Nome dos arquivos" hint={`Exemplo: ${exampleName(s.rename)}`}>
              <input className={inputCls} value={s.rename} onChange={(e) => setS({ rename: e.target.value })} />
              <div className="flex flex-wrap gap-1">
                {TOKENS.map((t) => (
                  <button key={t} className="rounded border border-edge px-1 text-[10.5px] text-ink-3 hover:text-ink" onClick={() => setS({ rename: s.rename + t })}>{t}</button>
                ))}
              </div>
            </Field>
            <div className="flex gap-1">
              <Button variant="primary" onClick={saveProfile} disabled={!dirty && !!draft.id}>Salvar perfil</Button>
              {profile && !profile.builtin ? <Button variant="danger" onClick={removeProfile}><Trash2 size={13} />Excluir</Button> : null}
            </div>
          </div>
        ) : null}
      </aside>

      {/* O que e para onde + marca d'água */}
      <section className="min-w-0 flex-1 overflow-auto p-5">
        {error ? <p className="mb-3 rounded-md border border-bad/30 bg-bad/10 px-3 py-2 text-[12.5px] text-bad">{error}</p> : null}
        {notice ? <p className="mb-3 rounded-md bg-panel-3 px-3 py-2 text-[12.5px] text-ink">{notice}</p> : null}
        <h2 className="mb-3 text-[15px] font-semibold">Exportar</h2>
        <div className="grid max-w-3xl grid-cols-2 gap-4">
          <Field label="Fotos de">
            <select className={inputCls} value={scope} onChange={(e) => setScope(e.target.value)}>
              <option value="all">Catálogo inteiro</option>
              {events.length ? <optgroup label="Eventos">{events.map((e) => <option key={e.id} value={`event:${e.id}`}>{e.name}</option>)}</optgroup> : null}
              {folders.length ? <optgroup label="Pastas">{folders.map((f) => <option key={f.id} value={`folder:${f.id}`}>{basename(f.path)}</option>)}</optgroup> : null}
            </select>
          </Field>
          <Field label="Quais" hint={count == null ? "Contando…" : `${fmtInt(count)} ${count === 1 ? "foto" : "fotos"}`}>
            <select className={inputCls} value={which} onChange={(e) => setWhich(e.target.value as Which)}>
              {WHICH.map((w) => <option key={w.id} value={w.id}>{w.label}</option>)}
            </select>
          </Field>
          <Field label="Pasta de destino">
            <div className="flex gap-1">
              <input className={cx(inputCls, "flex-1")} value={dest} placeholder="Escolha ou cole o caminho da pasta" title={dest} aria-label="Pasta de destino"
                onChange={(e) => { setDest(e.target.value); localStorage.setItem(DEST_KEY, e.target.value); }} />
              <Button onClick={pickDest}><FolderOpen size={13} />Escolher…</Button>
            </div>
          </Field>
          <Field label="Perfil" hint={profile ? describe(profile.settings) : undefined}>
            <select className={inputCls} value={sel ?? ""} onChange={(e) => setSel(e.target.value)}>
              {profiles.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </Field>
        </div>
        <label className="mt-3 flex items-center gap-2 text-[12.5px] text-ink-2">
          <input type="checkbox" checked={skip} onChange={(e) => setSkip(e.target.checked)} />
          Pular fotos já exportadas para esta pasta com a mesma edição e o mesmo perfil
        </label>
        <div className="mt-4 flex items-center gap-3">
          <Button variant="primary" className="h-8 px-4" onClick={start} disabled={starting || !profile || !dest || !count}>
            {starting ? "Preparando…" : count === 1 ? "Exportar 1 foto" : `Exportar ${count ? fmtInt(count) : ""} fotos`}
          </Button>
          <span className="text-[11.5px] text-ink-3">Nada é sobrescrito: se o nome já existir, o arquivo novo ganha “(2)”.</span>
        </div>

        <h2 className="mt-8 mb-3 text-[15px] font-semibold">Marca d'água e autoria</h2>
        {config ? (
          <div className="flex max-w-3xl gap-5">
            <div className="flex w-72 shrink-0 flex-col gap-3">
              <Field label="Imagem da marca (PNG transparente)">
                <div className="flex gap-1">
                  <input className={cx(inputCls, "flex-1")} value={config.watermark.path ?? ""} placeholder="Escolha ou cole o caminho do PNG" title={config.watermark.path ?? ""} aria-label="Arquivo da marca d'água"
                    onChange={(e) => setWm({ path: e.target.value || null })} />
                  <Button onClick={pickWatermark}>Escolher…</Button>
                </div>
              </Field>
              <Field label="Posição">
                <div className="grid w-24 grid-cols-3 gap-1" role="radiogroup" aria-label="Posição da marca d'água">
                  {POSITIONS.map((p) => (
                    <button key={p} role="radio" aria-checked={config.watermark.position === p} title={POS_LABEL[p]} aria-label={POS_LABEL[p]} onClick={() => setWm({ position: p })}
                      className={cx("h-6 rounded-sm border", config.watermark.position === p ? "border-accent bg-accent/40" : "border-edge-strong hover:bg-panel-3")} />
                  ))}
                </div>
              </Field>
              <Field label={`Tamanho: ${Math.round(config.watermark.scale_pct)}% da largura`}>
                <input type="range" min={3} max={60} value={config.watermark.scale_pct} onChange={(e) => setWm({ scale_pct: Number(e.target.value) })} />
              </Field>
              <Field label={`Opacidade: ${Math.round(config.watermark.opacity * 100)}%`}>
                <input type="range" min={5} max={100} value={Math.round(config.watermark.opacity * 100)} onChange={(e) => setWm({ opacity: Number(e.target.value) / 100 })} />
              </Field>
              <Field label={`Margem: ${config.watermark.margin_pct.toFixed(1).replace(".", ",")}%`}>
                <input type="range" min={0} max={15} step={0.5} value={config.watermark.margin_pct} onChange={(e) => setWm({ margin_pct: Number(e.target.value) })} />
              </Field>
              <Field label="Autor"><input className={inputCls} value={config.identity.author} onChange={(e) => setId({ author: e.target.value })} placeholder="Seu nome" /></Field>
              <Field label="Direitos autorais"><input className={inputCls} value={config.identity.copyright} onChange={(e) => setId({ copyright: e.target.value })} placeholder="© 2026 Seu nome" /></Field>
              <div><Button variant="primary" onClick={() => saveConfig()} disabled={!configDirty}>Salvar</Button></div>
            </div>
            <div className="min-w-0 flex-1">
              <div className="flex aspect-[3/2] items-center justify-center overflow-hidden rounded-md bg-black/40">
                {wmUrl ? <img src={wmUrl} alt="Prévia da marca d'água" className="max-h-full max-w-full object-contain" /> : <span className="px-4 text-center text-[12px] text-ink-3">{wmErr ?? (firstPhoto ? "Gerando prévia…" : "Sem foto para a prévia")}</span>}
              </div>
              <p className="mt-1 text-[11px] text-ink-3">Prévia sobre a primeira foto do filtro. Na exportação a marca é aplicada no tamanho final.</p>
            </div>
          </div>
        ) : null}
      </section>

      {/* Fila */}
      <aside className="flex w-80 shrink-0 flex-col overflow-auto border-l border-edge bg-panel">
        <PanelTitle>Fila e histórico</PanelTitle>
        {jobs.length === 0 ? <p className="px-3 text-[12px] text-ink-3">Nenhuma exportação ainda.</p> : null}
        {jobs.map((j) => {
          const lp = live[j.id];
          const running = j.status === "running";
          const done = running && lp ? lp.done + lp.skipped : j.done + j.skipped;
          const failed = running && lp ? lp.failed : j.failed;
          const pct = j.total ? ((done + failed) / j.total) * 100 : 0;
          return (
            <div key={j.id} className="mx-2 mb-2 rounded-md border border-edge p-2 text-[12px]">
              <div className="flex items-center gap-2">
                <span className="min-w-0 flex-1 truncate font-medium text-ink" title={j.dest_path}>{j.profile_name} → {basename(j.dest_path)}</span>
                <span className={cx("text-[11px]", j.status === "failed" ? "text-warn" : j.status === "completed" ? "text-ok" : "text-ink-3")}>{STATUS[j.status]}</span>
              </div>
              <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-panel-3" role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}>
                <div className={cx("h-full", failed ? "bg-warn" : "bg-accent")} style={{ width: `${pct}%` }} />
              </div>
              <div className="tnum mt-1 text-[11px] text-ink-3">
                {fmtInt(done)} de {fmtInt(j.total)}{j.skipped ? ` · ${fmtInt(running && lp ? lp.skipped : j.skipped)} já existiam` : ""}{failed ? ` · ${fmtInt(failed)} com erro` : ""}
                {running && lp ? <Speed p={lp} /> : null}
                {!running && j.status === "completed" ? <Duration job={j} /> : null}
                {lp ? <Stages p={lp} /> : null}
              </div>
              <div className="mt-1.5 flex flex-wrap gap-1">
                {running ? <Button variant="ghost" className="h-6 px-2 text-[11px]" onClick={() => act(() => api.pauseExport(j.id))}><Pause size={11} />Pausar</Button> : null}
                {running || j.status === "queued" ? <Button variant="ghost" className="h-6 px-2 text-[11px]" onClick={() => act(() => api.cancelExport(j.id))}><X size={11} />Cancelar</Button> : null}
                {["paused", "interrupted", "cancelled", "failed"].includes(j.status) ? (
                  <Button variant="ghost" className="h-6 px-2 text-[11px]" onClick={() => act(() => api.resumeExport(j.id))}><Play size={11} />{j.status === "failed" ? "Tentar de novo" : "Retomar"}</Button>
                ) : null}
                {failed ? <Button variant="ghost" className="h-6 px-2 text-[11px]" onClick={() => api.exportJobErrors(j.id).then((list) => setErrors({ job: j.id, list })).catch(fail)}>Ver erros</Button> : null}
                <Button variant="ghost" className="h-6 px-2 text-[11px]" onClick={() => revealItemInDir(j.dest_path).catch(fail)}><FolderOpen size={11} />Pasta</Button>
                {!running ? <Button variant="ghost" className="h-6 px-2 text-[11px]" title="Remover do histórico (os arquivos exportados ficam)" onClick={() => act(() => api.deleteExportJob(j.id))}><Trash2 size={11} /></Button> : null}
              </div>
              {errors?.job === j.id ? (
                <ul className="mt-1.5 max-h-40 overflow-auto text-[11px] text-ink-2">
                  {errors.list.map(([f, m], i) => <li key={i}><span className="text-ink">{f}</span>: {m}</li>)}
                </ul>
              ) : null}
            </div>
          );
        })}
      </aside>
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className="mb-1 text-[11px] font-semibold uppercase tracking-wide text-ink-3">{title}</legend>
      {children}
    </fieldset>
  );
}

function describe(s: ExportSettings) {
  const size = s.resize ? `${MODE_LABEL[s.resize.mode].toLowerCase()} ${s.resize.pixels} px` : "resolução total";
  const sharp = s.sharpen ? ` · nitidez ${TARGET_LABEL[s.sharpen.target].toLowerCase()}` : "";
  const limit = s.max_kb ? ` · até ${s.max_kb} K` : "";
  return `JPEG ${s.quality} · ${size}${sharp}${limit}${s.watermark ? " · marca d'água" : ""}`;
}

/** Velocidade medida desta execução e tempo estimado para terminar. */
function Speed({ p }: { p: ExportProgress }) {
  if (p.run_done < 1 || p.elapsed_ms < 500) return <div className="truncate">{p.current ?? "Começando…"}</div>;
  const rate = p.run_done / (p.elapsed_ms / 1000);
  const left = Math.max(0, p.total - p.done - p.skipped - p.failed);
  return (
    <div>
      {rate.toLocaleString("pt-BR", { maximumFractionDigits: 1 })} fotos/s · faltam {fmtDuration(left / rate)}
    </div>
  );
}

/** Média por foto de cada etapa, medida nesta execução: mostra onde está o gargalo. */
function Stages({ p }: { p: ExportProgress }) {
  const n = p.run_done;
  const total = (p.stages_ms ?? []).reduce((a, b) => a + b, 0);
  if (!p.stages_ms || n < 1 || total === 0) return null;
  const parts = p.stages_ms.map((ms, i) => `${STAGE_NAMES[i]} ${Math.round(ms / n)}`);
  // Ler e gravar dependem do disco; se pesam mais de um terço, o disco é o gargalo.
  const disk = (p.stages_ms[0] + p.stages_ms[6]) / total;
  return (
    <div className="mt-0.5 text-[10.5px] leading-snug text-ink-3" title="Tempo médio de cada etapa por foto, em milissegundos, em cada núcleo">
      Por foto (ms): {parts.join(" · ")} · {p.threads} em paralelo
      {disk > 0.33 ? (
        <div className="mt-0.5 text-warn">
          O disco está limitando a velocidade ({Math.round(disk * 100)}% do tempo lendo e gravando). Cartão de memória, pendrive e HD externo são lentos: importe copiando as fotos para o SSD e exporte para o SSD.
        </div>
      ) : null}
    </div>
  );
}

/** Tempo total e velocidade média de um trabalho concluído. */
function Duration({ job }: { job: ExportJob }) {
  if (!job.started_at || !job.finished_at) return null;
  const secs = (new Date(job.finished_at).getTime() - new Date(job.started_at).getTime()) / 1000;
  const n = job.done + job.failed;
  if (!(secs > 0) || n === 0) return null;
  return (
    <div>
      Concluído em {fmtDuration(secs)} · {(n / secs).toLocaleString("pt-BR", { maximumFractionDigits: 1 })} fotos/s
    </div>
  );
}

function fmtDuration(secs: number): string {
  if (!isFinite(secs)) return "—";
  const s = Math.round(secs);
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  return `${m} min ${String(s % 60).padStart(2, "0")} s`;
}
