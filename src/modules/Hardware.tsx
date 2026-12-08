import { useEffect, useState } from "react";
import { api, errMsg, type HardwareInfo, type LiveUsage } from "../lib/api";
import { Meter, Stat } from "../components/ui";
import { fmtBytes } from "../lib/format";

const pct = (n: number) => `${Math.round(n)}%`;

export function HardwareMonitor() {
  const [hw, setHw] = useState<HardwareInfo | null>(null);
  const [usage, setUsage] = useState<LiveUsage | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    api.hardware().then(setHw).catch((e) => setError(errMsg(e)));
    let alive = true;
    const tick = () => api.usage().then((u) => alive && setUsage(u)).catch(() => {});
    tick();
    const t = setInterval(tick, 1000);
    return () => {
      alive = false;
      clearInterval(t);
    };
  }, []);

  if (error) return <p className="p-6 text-bad">{error}</p>;
  if (!hw) return null;
  const memPct = usage ? (usage.usedMemoryBytes / Math.max(1, usage.totalMemoryBytes)) * 100 : 0;

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-6xl">
        <h1 className="mb-1 text-[17px] font-semibold">Monitor do sistema</h1>
        <p className="mb-5 text-[12px] text-ink-3">Leitura ao vivo do sistema (atualizada a cada segundo). GPU, temperatura e uso de disco entram com a aceleração por hardware na Fase 6.</p>

        <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
          <Stat label="CPU" value={usage ? pct(usage.cpuPercent) : "—"} sub={hw.cpuBrand || "—"} />
          <Stat label="Memória em uso" value={usage ? fmtBytes(usage.usedMemoryBytes) : "—"} sub={`de ${fmtBytes(hw.totalMemoryBytes)}${usage ? ` · ${pct(memPct)}` : ""}`} />
          <Stat label="PhotoFlow" value={usage ? fmtBytes(usage.processMemoryBytes) : "—"} sub="memória deste processo" />
          <Stat label="Sistema" value={`${hw.os}`} sub={`${hw.osVersion} · ${hw.arch}`} />
        </div>

        <div className="mt-4 grid gap-4 lg:grid-cols-2">
          <section className="rounded-lg border border-edge bg-panel p-4">
            <h2 className="mb-3 text-[12.5px] font-semibold">Uso por núcleo lógico</h2>
            {usage ? (
              <div className="grid grid-cols-2 gap-x-5 gap-y-2">
                {usage.perCorePercent.map((v, i) => (
                  <div key={i} className="flex items-center gap-2 text-[11px]">
                    <span className="tnum w-7 text-ink-3">{i}</span>
                    <Meter value={v} label={`Núcleo ${i}`} />
                    <span className="tnum w-9 text-right text-ink-2">{pct(v)}</span>
                  </div>
                ))}
              </div>
            ) : (
              <p className="text-[12px] text-ink-3">Coletando…</p>
            )}
          </section>

          <section className="rounded-lg border border-edge bg-panel p-4">
            <h2 className="mb-3 text-[12.5px] font-semibold">Configuração adaptativa</h2>
            <dl className="space-y-1.5 text-[12px]">
              <div className="flex justify-between"><dt className="text-ink-3">Núcleos físicos / lógicos</dt><dd className="tnum">{hw.physicalCores} / {hw.logicalCores}</dd></div>
              <div className="flex justify-between"><dt className="text-ink-3">Threads de importação</dt><dd className="tnum">{hw.suggestedImportThreads}</dd></div>
              <div className="flex justify-between"><dt className="text-ink-3">Threads de exportação e de presets em lote</dt><dd className="tnum">{hw.logicalCores}</dd></div>
              <div className="flex justify-between"><dt className="text-ink-3">Threads da revelação ao vivo</dt><dd className="tnum">{hw.suggestedRenderThreads}</dd></div>
            </dl>
            <p className="mt-3 text-[11px] text-ink-3">
              Importação: núcleos físicos + 1, deixando um núcleo lógico livre para a interface. Exportação e presets em lote usam todos os threads lógicos, limitados pela memória livre
              (JPEG reduzido ≈0,15 GB por foto em processamento; RAW em resolução total ≈0,8 GB).
            </p>
          </section>
        </div>

        <section className="mt-4 rounded-lg border border-edge bg-panel p-4">
          <h2 className="mb-3 text-[12.5px] font-semibold">Discos</h2>
          <table className="w-full text-[12px]">
            <thead className="text-left text-[11px] text-ink-3">
              <tr>
                <th className="pb-2 font-medium">Volume</th>
                <th className="pb-2 font-medium">Tipo</th>
                <th className="pb-2 font-medium">Ocupação</th>
                <th className="pb-2 text-right font-medium">Livre</th>
                <th className="pb-2 text-right font-medium">Total</th>
              </tr>
            </thead>
            <tbody>
              {hw.disks.map((d) => {
                const used = d.totalBytes ? ((d.totalBytes - d.availableBytes) / d.totalBytes) * 100 : 0;
                return (
                  <tr key={d.mountPoint} className="border-t border-edge/60">
                    <td className="py-2 pr-3"><span className="font-mono text-[11px]">{d.mountPoint}</span> <span className="text-ink-3">{d.name}</span></td>
                    <td className="py-2 pr-3 text-ink-2">{d.kind}{d.removable ? " · removível" : ""}</td>
                    <td className="w-48 py-2 pr-3"><Meter value={used} label={`Ocupação de ${d.mountPoint}`} /></td>
                    <td className="tnum py-2 text-right whitespace-nowrap">{fmtBytes(d.availableBytes)}</td>
                    <td className="tnum py-2 pl-4 text-right whitespace-nowrap text-ink-2">{fmtBytes(d.totalBytes)}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </section>
      </div>
    </div>
  );
}
