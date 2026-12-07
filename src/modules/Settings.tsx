import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, errMsg, type AppStatus } from "../lib/api";
import { Button } from "../components/ui";
import { fmtInt } from "../lib/format";

type Msg = { kind: "ok" | "bad" | "info"; text: string; path?: string };

export function Settings({ status, onCatalogChanged }: { status: AppStatus; onCatalogChanged: () => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [msg, setMsg] = useState<Msg | null>(null);
  const [libraw, setLibraw] = useState<string | null>(null);
  useEffect(() => {
    api.rawEngine().then((r) => setLibraw(r.libraw)).catch(() => {});
  }, []);

  async function run(key: string, fn: () => Promise<Msg | void>) {
    setBusy(key);
    setMsg(null);
    try {
      const m = await fn();
      if (m) setMsg(m);
    } catch (e) {
      setMsg({ kind: "bad", text: errMsg(e) });
    } finally {
      setBusy(null);
    }
  }

  const filters = [{ name: "Catálogo PhotoFlow", extensions: ["pfcat"] }];

  return (
    <div className="h-full overflow-auto p-6">
      <div className="mx-auto max-w-3xl">
        <h1 className="mb-5 text-[17px] font-semibold">Configurações</h1>

        <Section title="Catálogo">
          <p className="font-mono text-[11.5px] break-all text-ink-2">{status.catalogPath}</p>
          <div className="mt-3 flex flex-wrap gap-2">
            <Button disabled={!!busy} onClick={() => status.catalogPath && revealItemInDir(status.catalogPath).catch((e) => setMsg({ kind: "bad", text: errMsg(e) }))}>Mostrar no disco</Button>
            <Button
              disabled={!!busy || status.importRunning}
              onClick={() =>
                run("open", async () => {
                  const p = await open({ multiple: false, directory: false, filters, title: "Abrir catálogo" });
                  if (typeof p !== "string") return;
                  await api.openCatalog(p);
                  onCatalogChanged();
                  return { kind: "ok", text: "Catálogo aberto." };
                })
              }
            >
              Abrir outro…
            </Button>
            <Button
              disabled={!!busy || status.importRunning}
              onClick={() =>
                run("new", async () => {
                  const p = await save({ filters, title: "Criar catálogo", defaultPath: status.defaultCatalogPath });
                  if (!p) return;
                  await api.openCatalog(p);
                  onCatalogChanged();
                  return { kind: "ok", text: "Novo catálogo criado e aberto." };
                })
              }
            >
              Criar novo…
            </Button>
            <Button
              variant="ghost"
              disabled={!!busy || status.importRunning}
              onClick={() =>
                run("close", async () => {
                  await api.closeCatalog();
                  onCatalogChanged();
                })
              }
            >
              Fechar catálogo
            </Button>
          </div>
        </Section>

        <Section title="Segurança dos dados">
          <Row
            label="Backup do catálogo"
            desc="Cópia consistente via API de backup do SQLite, verificada com integrity_check. Mantém os 10 mais recentes em Backups/, ao lado do catálogo."
            action={
              <Button disabled={!!busy} onClick={() => run("backup", async () => ({ kind: "ok", text: "Backup criado e verificado.", path: await api.backup() }))}>
                {busy === "backup" ? "Criando…" : "Fazer backup agora"}
              </Button>
            }
          />
          <Row
            label="Verificar integridade"
            desc="Executa PRAGMA integrity_check e foreign_key_check no banco do catálogo."
            action={
              <Button
                disabled={!!busy}
                onClick={() =>
                  run("integrity", async () => {
                    const r = await api.integrityCheck();
                    return r.length === 0 ? { kind: "ok", text: "Catálogo íntegro." } : { kind: "bad", text: `Problemas encontrados:\n${r.join("\n")}` };
                  })
                }
              >
                {busy === "integrity" ? "Verificando…" : "Verificar"}
              </Button>
            }
          />
          <Row
            label="Localizar arquivos ausentes"
            desc="Confere se cada foto ainda existe no disco. Marca as ausentes; nada é apagado do catálogo nem do disco."
            action={
              <Button
                disabled={!!busy}
                onClick={() =>
                  run("verify", async () => {
                    const r = await api.verifyFiles();
                    onCatalogChanged();
                    return { kind: r.missing ? "info" : "ok", text: `${fmtInt(r.checked)} arquivos conferidos, ${fmtInt(r.missing)} ausente(s).` };
                  })
                }
              >
                {busy === "verify" ? "Conferindo…" : "Conferir"}
              </Button>
            }
          />
        </Section>

        {msg ? (
          <div className={`mb-4 rounded-md px-3 py-2 text-[12px] whitespace-pre-wrap ${msg.kind === "ok" ? "bg-ok/10 text-ok" : msg.kind === "bad" ? "bg-bad/10 text-bad" : "bg-warn/10 text-warn"}`} role="status">
            {msg.text}
            {msg.path ? (
              <button className="mt-1 block font-mono text-[11px] text-ink-2 hover:underline" onClick={() => revealItemInDir(msg.path!).catch(() => {})}>
                {msg.path}
              </button>
            ) : null}
          </div>
        ) : null}

        <Section title="Privacidade">
          <p className="text-[12px] leading-relaxed text-ink-2">
            Todo o processamento é local. O PhotoFlow Studio não envia fotografias, metadados nem telemetria para servidores externos e não depende de serviços em nuvem
            nem de software da Adobe. Os arquivos originais são somente lidos.
          </p>
        </Section>

        <p className="text-[11px] text-ink-3">
          PhotoFlow Studio v{status.version}
          {libraw ? ` · LibRaw ${libraw} (CDDL-1.0)` : ""}
        </p>
      </div>
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="mb-4 rounded-lg border border-edge bg-panel p-4">
      <h2 className="mb-3 text-[12.5px] font-semibold">{title}</h2>
      {children}
    </section>
  );
}

function Row({ label, desc, action }: { label: string; desc: string; action: React.ReactNode }) {
  return (
    <div className="flex items-center gap-4 border-t border-edge/60 py-3 first:border-0 first:pt-0 last:pb-0">
      <div className="min-w-0 flex-1">
        <p className="text-[12.5px]">{label}</p>
        <p className="mt-0.5 text-[11.5px] text-ink-3">{desc}</p>
      </div>
      {action}
    </div>
  );
}
