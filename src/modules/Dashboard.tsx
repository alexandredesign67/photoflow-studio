import { useEffect, useState } from "react";
import { Download } from "lucide-react";
import { api, errMsg, type CatalogStats, type HardwareInfo, type ImportSession } from "../lib/api";
import { Button, Stat } from "../components/ui";
import { fmtBytes, fmtDateTime, fmtDuration, fmtInt, basename } from "../lib/format";
import type { Module } from "../App";

export function Dashboard({ revision, onImport, onGo }: { revision: number; onImport: () => void; onGo: (m: Module) => void }) {
  const [stats, setStats] = useState<CatalogStats | null>(null);
  const [sessions, setSessions] = useState<ImportSession[]>([]);
  const [hw, setHw] = useState<HardwareInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([api.stats(), api.importSessions(), api.hardware()])
      .then(([s, i, h]) => {
        setStats(s);
        setSessions(i.slice(0, 6));
        setHw(h);
      })
      .catch((e) => setError(errMsg(e)));
  }, [revision]);

  if (error) return <p className="p-6 text-bad">{error}</p>;
  if (!stats) return null;

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-6xl">
        <div className="mb-5 flex items-center justify-between">
          <h1 className="text-[17px] font-semibold">Dashboard</h1>
          <Button variant="primary" onClick={onImport}>
            <Download size={14} /> Importar
          </Button>
        </div>
        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          <Stat label="Fotografias" value={fmtInt(stats.photos)} sub={`${fmtInt(stats.raw)} RAW · ${fmtBytes(stats.total_bytes)}`} />
          <Stat label="Pastas" value={fmtInt(stats.folders)} sub={stats.missing ? <span className="text-warn">{fmtInt(stats.missing)} arquivo(s) ausente(s)</span> : "Todos os arquivos encontrados"} />
          <Stat label="Eventos" value={fmtInt(stats.events)} />
          <Stat label="Duplicatas" value={fmtInt(stats.duplicate_groups)} sub="grupos de arquivos idênticos" />
        </div>

        <div className="mt-4 grid gap-4 lg:grid-cols-3">
          <section className="rounded-lg border border-edge bg-panel lg:col-span-2">
            <div className="flex items-center justify-between border-b border-edge px-4 py-2.5">
              <h2 className="text-[12.5px] font-semibold">Importações recentes</h2>
              <button className="text-[12px] text-accent hover:underline" onClick={() => onGo("history")}>Ver histórico</button>
            </div>
            {sessions.length ? (
              <table className="w-full text-[12px]">
                <tbody>
                  {sessions.map((s) => (
                    <tr key={s.id} className="border-b border-edge/60 last:border-0">
                      <td className="px-4 py-2 text-ink-2">{fmtDateTime(s.started_at)}</td>
                      <td className="max-w-[260px] truncate px-2 py-2" title={s.source_path}>{basename(s.source_path)}</td>
                      <td className="px-2 py-2 text-ink-3">{s.mode === "copy" ? "Cópia" : "Referência"}</td>
                      <td className="tnum px-2 py-2 text-right">{fmtInt(s.files_imported)} fotos</td>
                      <td className="tnum px-4 py-2 text-right text-ink-3">{fmtDuration(s.duration_ms)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : (
              <p className="px-4 py-8 text-center text-ink-3">Nenhuma importação ainda.</p>
            )}
          </section>
          {hw ? (
            <section className="rounded-lg border border-edge bg-panel p-4">
              <h2 className="mb-3 text-[12.5px] font-semibold">Este computador</h2>
              <dl className="space-y-1.5 text-[12px]">
                <div className="flex justify-between gap-3"><dt className="text-ink-3">CPU</dt><dd className="truncate text-right" title={hw.cpuBrand}>{hw.cpuBrand || "—"}</dd></div>
                <div className="flex justify-between"><dt className="text-ink-3">Núcleos</dt><dd className="tnum">{hw.physicalCores} físicos / {hw.logicalCores} lógicos</dd></div>
                <div className="flex justify-between"><dt className="text-ink-3">Memória</dt><dd className="tnum">{fmtBytes(hw.totalMemoryBytes)}</dd></div>
                <div className="flex justify-between"><dt className="text-ink-3">Threads de importação</dt><dd className="tnum">{hw.suggestedImportThreads}</dd></div>
              </dl>
              <button className="mt-3 text-[12px] text-accent hover:underline" onClick={() => onGo("hardware")}>Abrir monitor</button>
            </section>
          ) : null}
        </div>
      </div>
    </div>
  );
}
