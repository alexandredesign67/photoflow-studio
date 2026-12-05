import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { api, errMsg, type AppStatus, type EventRow } from "../lib/api";
import { Button, Meter, cx, inputCls, inputSmCls } from "../components/ui";
import { fmtDuration, fmtInt } from "../lib/format";
import { Modal } from "./Library";
import type { ImportState } from "../App";

export function ImportDialog({ status, state, onStart, onFailed, onClose }: { status: AppStatus; state: ImportState; onStart: () => void; onFailed: () => void; onClose: () => void }) {
  const [source, setSource] = useState("");
  const [mode, setMode] = useState<"reference" | "copy">("reference");
  const [dest, setDest] = useState(status.defaultLibraryPath);
  const [events, setEvents] = useState<EventRow[]>([]);
  const [eventId, setEventId] = useState("");
  const [recursive, setRecursive] = useState(true);
  const [skipDup, setSkipDup] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);

  useEffect(() => {
    api.events().then(setEvents).catch(() => {});
  }, []);

  async function pick(set: (p: string) => void, title: string) {
    const p = await open({ directory: true, multiple: false, title });
    if (typeof p === "string") set(p);
  }

  async function start() {
    setError(null);
    try {
      onStart();
      await api.startImport({
        source,
        mode: mode === "copy" ? { kind: "copy", destRoot: dest } : { kind: "reference" },
        eventId: eventId || null,
        recursive,
        skipDuplicates: skipDup,
      });
    } catch (e) {
      onFailed();
      setError(errMsg(e));
    }
  }

  const { progress, report, running } = state;
  const phase = running || report || state.error;

  if (phase && !error) {
    const pct = progress && progress.total ? (progress.processed / progress.total) * 100 : 0;
    return (
      <Modal title={running ? "Importando…" : state.error ? "Importação falhou" : "Importação concluída"} onClose={running ? undefined : onClose} width={480}>
        {running ? (
          <>
            <p className="mb-2 text-[12px] text-ink-2">
              {progress?.phase === "scanning" || !progress ? "Procurando arquivos…" : `${fmtInt(progress.processed)} de ${fmtInt(progress.total)} arquivos analisados`}
            </p>
            <Meter value={pct} label="Progresso da importação" />
            {progress ? (
              <p className="tnum mt-2 text-[11.5px] text-ink-3">
                {fmtInt(progress.imported)} importadas · {fmtInt(progress.duplicates)} duplicatas · {fmtInt(progress.errors)} erros
              </p>
            ) : null}
            <div className="mt-5 flex justify-end gap-2">
              <Button variant="ghost" onClick={onClose}>Continuar em segundo plano</Button>
              <Button
                variant="danger"
                disabled={cancelling}
                onClick={async () => {
                  setCancelling(true);
                  await api.cancelImport().catch(() => {});
                }}
              >
                {cancelling ? "Cancelando…" : "Cancelar"}
              </Button>
            </div>
          </>
        ) : state.error ? (
          <>
            <p className="text-[12.5px] text-bad">{state.error}</p>
            <p className="mt-2 text-[12px] text-ink-3">Nenhum arquivo de origem foi alterado.</p>
            <div className="mt-5 flex justify-end"><Button onClick={onClose}>Fechar</Button></div>
          </>
        ) : report ? (
          <>
            {report.status === "interrupted" ? <p className="mb-3 rounded-md bg-warn/10 px-2.5 py-1.5 text-[12px] text-warn">Importação cancelada. As fotos já processadas permanecem no catálogo.</p> : null}
            <dl className="tnum grid grid-cols-2 gap-x-6 gap-y-1.5 text-[12.5px]">
              <dt className="text-ink-3">Arquivos encontrados</dt><dd className="text-right">{fmtInt(report.filesFound)}</dd>
              <dt className="text-ink-3">Importados</dt><dd className="text-right text-ok">{fmtInt(report.imported)}</dd>
              <dt className="text-ink-3">Duplicatas ignoradas</dt><dd className="text-right">{fmtInt(report.duplicates)}</dd>
              <dt className="text-ink-3">Já estavam no catálogo</dt><dd className="text-right">{fmtInt(report.alreadyInCatalog)}</dd>
              <dt className="text-ink-3">Não suportados</dt><dd className="text-right">{fmtInt(report.unsupported)}</dd>
              <dt className="text-ink-3">Erros</dt><dd className={cx("text-right", report.errors.length ? "text-bad" : "")}>{fmtInt(report.errors.length)}</dd>
              <dt className="text-ink-3">Duração</dt><dd className="text-right">{fmtDuration(report.durationMs)}</dd>
              <dt className="text-ink-3">Threads usadas</dt><dd className="text-right">{report.threads}</dd>
            </dl>
            {report.errors.length ? (
              <div className="mt-3 max-h-40 overflow-auto rounded-md border border-edge bg-panel p-2 font-mono text-[10.5px]">
                {report.errors.slice(0, 200).map((e, i) => (
                  <p key={i} className="mb-1 break-all"><span className="text-ink-2">{e.path}</span><br /><span className="text-bad">{e.message}</span></p>
                ))}
              </div>
            ) : null}
            <div className="mt-5 flex justify-end"><Button variant="primary" onClick={onClose}>Fechar</Button></div>
          </>
        ) : null}
      </Modal>
    );
  }

  return (
    <Modal title="Importar fotografias" onClose={onClose} width={520}>
      <div className="flex flex-col gap-4 text-[12.5px]">
        <div>
          <p className="mb-1.5 text-[12px] text-ink-2">Origem (cartão ou pasta)</p>
          <div className="flex gap-2">
            <input readOnly className={cx(inputSmCls, "min-w-0 flex-1 font-mono")} value={source} placeholder="Nenhuma pasta selecionada" />
            <Button onClick={() => pick(setSource, "Escolher origem")}><FolderOpen size={14} /> Escolher</Button>
          </div>
        </div>

        <fieldset>
          <legend className="mb-1.5 text-[12px] text-ink-2">Modo</legend>
          <div className="grid grid-cols-2 gap-2">
            {([
              ["reference", "Referenciar", "Cataloga os arquivos onde estão. Nada é copiado."],
              ["copy", "Copiar para a biblioteca", "Copia com verificação BLAKE3 e organiza por data. A origem não é alterada."],
            ] as const).map(([id, label, desc]) => (
              <label key={id} className={cx("cursor-pointer rounded-lg border p-2.5", mode === id ? "border-accent bg-accent/10" : "border-edge-strong hover:bg-panel-3")}>
                <input type="radio" name="mode" className="sr-only" checked={mode === id} onChange={() => setMode(id)} />
                <span className="block font-medium">{label}</span>
                <span className="mt-0.5 block text-[11.5px] text-ink-3">{desc}</span>
              </label>
            ))}
          </div>
        </fieldset>

        {mode === "copy" ? (
          <div>
            <p className="mb-1.5 text-[12px] text-ink-2">Destino</p>
            <div className="flex gap-2">
              <input readOnly className={cx(inputSmCls, "min-w-0 flex-1 font-mono")} value={dest} />
              <Button onClick={() => pick(setDest, "Escolher destino")}><FolderOpen size={14} /> Escolher</Button>
            </div>
            <p className="mt-1 text-[11px] text-ink-3">Estrutura: Destino/AAAA/AAAA-MM-DD/arquivo. Nomes repetidos recebem sufixo; nada é sobrescrito.</p>
          </div>
        ) : null}

        <label className="flex flex-col gap-1.5">
          <span className="text-[12px] text-ink-2">Evento (opcional)</span>
          <select className={inputCls} value={eventId} onChange={(e) => setEventId(e.target.value)}>
            <option value="">Sem evento</option>
            {events.map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
          </select>
        </label>

        <div className="flex flex-col gap-1.5">
          <label className="flex items-center gap-2"><input type="checkbox" checked={recursive} onChange={(e) => setRecursive(e.target.checked)} /> Incluir subpastas</label>
          <label className="flex items-center gap-2"><input type="checkbox" checked={skipDup} onChange={(e) => setSkipDup(e.target.checked)} /> Ignorar duplicatas (mesmo conteúdo já no catálogo)</label>
        </div>

        {error ? <p className="rounded-md bg-bad/10 px-2.5 py-1.5 text-[12px] text-bad">{error}</p> : null}

        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose}>Cancelar</Button>
          <Button variant="primary" disabled={!source || (mode === "copy" && !dest)} onClick={start}>Importar</Button>
        </div>
      </div>
    </Modal>
  );
}
