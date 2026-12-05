import { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { FolderOpen, Plus } from "lucide-react";
import { api, errMsg, type AppStatus } from "../lib/api";
import { Button, Logo } from "../components/ui";

export function Welcome({ status, onOpened }: { status: AppStatus; onOpened: () => void }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function run(path: string | null) {
    if (!path) return;
    setBusy(true);
    setError(null);
    try {
      await api.openCatalog(path);
      onOpened();
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-full items-center justify-center bg-app">
      <div className="w-[460px]">
        <div className="mb-8 flex items-center gap-3">
          <Logo size={36} />
          <div>
            <h1 className="text-[18px] font-semibold">PhotoFlow Studio</h1>
            <p className="text-[12px] text-ink-3">Professional Photography Workflow</p>
          </div>
        </div>
        <p className="mb-5 text-[13px] leading-relaxed text-ink-2">
          O catálogo guarda a organização, os metadados e (nas próximas fases) as edições não destrutivas. Os arquivos originais nunca são
          modificados. Você escolhe onde o catálogo fica.
        </p>
        <div className="flex flex-col gap-2">
          <Button
            variant="primary"
            className="h-9 justify-start"
            disabled={busy}
            onClick={async () => run(await save({ title: "Criar catálogo", defaultPath: status.defaultCatalogPath, filters: [{ name: "Catálogo PhotoFlow", extensions: ["pfcat"] }] }))}
          >
            <Plus size={15} /> Criar novo catálogo…
          </Button>
          <Button
            className="h-9 justify-start"
            disabled={busy}
            onClick={async () => {
              const p = await open({ title: "Abrir catálogo", multiple: false, directory: false, filters: [{ name: "Catálogo PhotoFlow", extensions: ["pfcat"] }] });
              run(typeof p === "string" ? p : null);
            }}
          >
            <FolderOpen size={15} /> Abrir catálogo existente…
          </Button>
          <button className="mt-1 text-left text-[12px] text-accent hover:underline" disabled={busy} onClick={() => run(status.defaultCatalogPath)}>
            Usar local padrão: <span className="font-mono text-[11px]">{status.defaultCatalogPath}</span>
          </button>
        </div>
        {error ? <p className="mt-4 rounded-md border border-bad/30 bg-bad/10 p-2.5 text-[12px] text-bad">{error}</p> : null}
      </div>
    </div>
  );
}
