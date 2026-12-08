import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Activity, Clock3, Settings as SettingsIcon } from "lucide-react";
import { api, errMsg, type AppStatus, type ImportProgress, type ImportReport, type PreviewProgress } from "./lib/api";
import { Logo, cx } from "./components/ui";
import { Welcome } from "./modules/Welcome";
import { Dashboard } from "./modules/Dashboard";
import { Library } from "./modules/Library";
import { Culling } from "./modules/Culling";
import { Develop } from "./modules/Develop";
import { Export } from "./modules/Export";
import { HardwareMonitor } from "./modules/Hardware";
import { History } from "./modules/History";
import { Settings } from "./modules/Settings";
import { ImportDialog } from "./modules/ImportDialog";
import { basename, fmtInt } from "./lib/format";

export type Module = "dashboard" | "library" | "culling" | "develop" | "export" | "presets" | "hardware" | "history" | "settings";

const MAIN: Array<{ id: Module; label: string; phase?: string }> = [
  { id: "dashboard", label: "Início" },
  { id: "library", label: "Biblioteca" },
  { id: "culling", label: "Triagem" },
  { id: "develop", label: "Revelação" },
  { id: "export", label: "Exportar" },
];

export type ImportState = { progress: ImportProgress | null; report: ImportReport | null; error: string | null; running: boolean };

export default function App() {
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [module, setModule] = useState<Module>("library");
  const [importOpen, setImportOpen] = useState(false);
  const [imp, setImp] = useState<ImportState>({ progress: null, report: null, error: null, running: false });
  const [revision, setRevision] = useState(0); // incrementa quando o catálogo muda
  const [bootError, setBootError] = useState<string | null>(null);
  const [previews, setPreviews] = useState<PreviewProgress | null>(null);
  const [previewTick, setPreviewTick] = useState(0); // novas prévias prontas (sem recarregar a seleção)

  const refreshStatus = useCallback(() => {
    api.appStatus().then(setStatus).catch((e) => setBootError(errMsg(e)));
  }, []);

  useEffect(refreshStatus, [refreshStatus]);

  useEffect(() => {
    const subs = [
      listen<ImportProgress>("import://progress", (e) => setImp((s) => ({ ...s, progress: e.payload, running: e.payload.phase !== "done" }))),
      listen<ImportReport>("import://done", (e) => {
        setImp((s) => ({ ...s, report: e.payload, running: false }));
        setRevision((r) => r + 1);
      }),
      listen<string>("import://failed", (e) => setImp((s) => ({ ...s, error: e.payload, running: false }))),
      listen<PreviewProgress>("previews://progress", (e) => {
        setPreviews(e.payload.done < e.payload.total ? e.payload : null);
        setPreviewTick((t) => t + 1);
      }),
      listen("previews://done", () => {
        setPreviews(null);
        setPreviewTick((t) => t + 1);
      }),
      listen("previews://failed", () => setPreviews(null)),
    ];
    return () => subs.forEach((p) => p.then((un) => un()));
  }, []);

  if (bootError) return <div className="p-8 text-bad">Falha ao iniciar: {bootError}</div>;
  if (!status) return null;
  if (!status.catalogPath) return <Welcome status={status} onOpened={refreshStatus} />;

  const bump = () => setRevision((r) => r + 1);

  return (
    <div className="flex h-full flex-col">
      {/* Barra superior */}
      <header className="flex h-11 shrink-0 items-center gap-4 border-b border-edge bg-panel px-3" data-tauri-drag-region>
        <div className="flex items-center gap-2 pr-2">
          <Logo />
          <span className="text-[13px] font-semibold tracking-wide">
            PhotoFlow <span className="font-normal text-ink-3">Studio</span>
          </span>
        </div>
        <nav aria-label="Módulos" className="flex h-full items-stretch">
          {MAIN.map((m) => (
            <button
              key={m.id}
              disabled={!!m.phase}
              title={m.phase ? `Disponível na ${m.phase}` : undefined}
              onClick={() => setModule(m.id)}
              aria-current={module === m.id ? "page" : undefined}
              className={cx(
                "relative flex items-center gap-1.5 px-3 text-[12.5px] transition-colors",
                m.phase ? "cursor-default text-ink-3/60" : module === m.id ? "text-ink" : "text-ink-2 hover:text-ink",
              )}
            >
              {m.label}
              {m.phase ? <span className="rounded border border-edge px-1 text-[9.5px] text-ink-3">{m.phase}</span> : null}
              {module === m.id ? <span className="absolute inset-x-3 bottom-0 h-0.5 rounded-full bg-accent" /> : null}
            </button>
          ))}
        </nav>
        <div className="ml-auto flex items-center gap-1">
          {previews && previews.total > 0 ? (
            <span className="mr-2 flex items-center gap-2 rounded-md bg-panel-3 px-2.5 py-1 text-[11.5px] text-ink-2" title="Prévias geradas a partir do JPEG que a câmera grava em cada arquivo">
              <span className="size-1.5 animate-pulse rounded-full bg-ok" />
              Prévias {fmtInt(previews.done)}/{fmtInt(previews.total)}
            </span>
          ) : null}
          {imp.running && imp.progress ? (
            <button onClick={() => setImportOpen(true)} className="mr-2 flex items-center gap-2 rounded-md bg-panel-3 px-2.5 py-1 text-[11.5px] text-ink-2">
              <span className="size-1.5 animate-pulse rounded-full bg-accent" />
              Importando {fmtInt(imp.progress.processed)}/{fmtInt(imp.progress.total)}
            </button>
          ) : null}
          {([
            ["hardware", "Monitor do sistema", Activity],
            ["history", "Histórico", Clock3],
            ["settings", "Configurações", SettingsIcon],
          ] as const).map(([id, label, Icon]) => (
            <button
              key={id}
              onClick={() => setModule(id)}
              title={label}
              aria-label={label}
              className={cx("rounded-md p-1.5", module === id ? "bg-panel-3 text-ink" : "text-ink-2 hover:bg-panel-3 hover:text-ink")}
            >
              <Icon size={16} />
            </button>
          ))}
        </div>
      </header>

      <main className="min-h-0 flex-1">
        {module === "dashboard" && <Dashboard revision={revision} onImport={() => setImportOpen(true)} onGo={setModule} />}
        {module === "library" && <Library revision={revision} previewTick={previewTick} onImport={() => setImportOpen(true)} onChanged={bump} />}
        {module === "develop" && <Develop revision={revision} previewTick={previewTick} />}
        {module === "export" && <Export revision={revision} />}
        {module === "culling" && <Culling revision={revision} previewTick={previewTick} />}
        {module === "hardware" && <HardwareMonitor />}
        {module === "history" && <History revision={revision} />}
        {module === "settings" && <Settings status={status} onCatalogChanged={() => { refreshStatus(); bump(); }} />}
      </main>

      <footer className="flex h-6 shrink-0 items-center gap-4 border-t border-edge bg-panel px-3 text-[11px] text-ink-3">
        <span title={status.catalogPath}>Catálogo: {basename(status.catalogPath)}</span>
        <span className="ml-auto">Processamento local · nenhuma foto sai do computador</span>
        <span>v{status.version}</span>
      </footer>

      {importOpen ? (
        <ImportDialog
          status={status}
          state={imp}
          onStart={() => setImp({ progress: null, report: null, error: null, running: true })}
          onFailed={() => setImp({ progress: null, report: null, error: null, running: false })}
          onClose={() => {
            setImportOpen(false);
            if (!imp.running) setImp({ progress: null, report: null, error: null, running: false });
          }}
        />
      ) : null}
    </div>
  );
}
