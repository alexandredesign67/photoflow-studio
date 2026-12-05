import { useEffect, useState } from "react";
import { api, errMsg, type ImportSession } from "../lib/api";
import { fmtDateTime, fmtDuration, fmtInt } from "../lib/format";
import { cx } from "../components/ui";

const STATUS: Record<string, [string, string]> = {
  completed: ["Concluída", "text-ok"],
  running: ["Em andamento", "text-accent"],
  interrupted: ["Interrompida", "text-warn"],
  failed: ["Falhou", "text-bad"],
};

export function History({ revision }: { revision: number }) {
  const [rows, setRows] = useState<ImportSession[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.importSessions().then(setRows).catch((e) => setError(errMsg(e)));
  }, [revision]);
  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-6xl">
        <h1 className="mb-1 text-[17px] font-semibold">Histórico</h1>
        <p className="mb-5 text-[12px] text-ink-3">Importações registradas no catálogo. Tarefas interrompidas por fechamento do app aparecem como “Interrompida”.</p>
        {error ? <p className="text-bad">{error}</p> : null}
        <div className="overflow-hidden rounded-lg border border-edge bg-panel">
          <table className="w-full text-[12px]">
            <thead className="bg-panel-2 text-left text-[11px] text-ink-3">
              <tr>
                <th className="px-3 py-2 font-medium">Início</th>
                <th className="px-3 py-2 font-medium">Origem</th>
                <th className="px-3 py-2 font-medium">Modo</th>
                <th className="px-3 py-2 font-medium">Situação</th>
                <th className="px-3 py-2 text-right font-medium">Encontrados</th>
                <th className="px-3 py-2 text-right font-medium">Importados</th>
                <th className="px-3 py-2 text-right font-medium">Duplicatas</th>
                <th className="px-3 py-2 text-right font-medium">Erros</th>
                <th className="px-3 py-2 text-right font-medium">Duração</th>
              </tr>
            </thead>
            <tbody>
              {(rows ?? []).map((s) => {
                const [label, cls] = STATUS[s.status] ?? [s.status, ""];
                return (
                  <tr key={s.id} className="border-t border-edge/60">
                    <td className="px-3 py-2 whitespace-nowrap text-ink-2">{fmtDateTime(s.started_at)}</td>
                    <td className="max-w-[340px] truncate px-3 py-2 font-mono text-[11px]" title={s.source_path}>{s.source_path}</td>
                    <td className="px-3 py-2" title={s.dest_path ?? undefined}>{s.mode === "copy" ? "Cópia" : "Referência"}</td>
                    <td className={cx("px-3 py-2", cls)}>{label}</td>
                    <td className="tnum px-3 py-2 text-right">{fmtInt(s.files_found)}</td>
                    <td className="tnum px-3 py-2 text-right">{fmtInt(s.files_imported)}</td>
                    <td className="tnum px-3 py-2 text-right">{fmtInt(s.duplicates)}</td>
                    <td className={cx("tnum px-3 py-2 text-right", s.errors ? "text-bad" : "")}>{fmtInt(s.errors)}</td>
                    <td className="tnum px-3 py-2 text-right text-ink-2">{fmtDuration(s.duration_ms)}</td>
                  </tr>
                );
              })}
              {rows && rows.length === 0 ? (
                <tr>
                  <td colSpan={9} className="px-3 py-10 text-center text-ink-3">Nenhuma importação registrada.</td>
                </tr>
              ) : null}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
