# PhotoFlow Studio: arquitetura

> Estado: **Fase 1 (Fundação) implementada.** Este documento registra as decisões, o que já existe e o que está planejado.
> Nada aqui promete tempo de exportação: números só depois de medidos no hardware de referência.

## 1. Visão geral

App desktop **local-first** para fotografia esportiva: importar, organizar, selecionar (culling), revelar RAW de forma não destrutiva e exportar em alto volume.

Regras globais (valem para todos os módulos):

- **Originais são somente leitura.** Nenhum módulo abre arquivo de origem para escrita. Edições são receitas no catálogo.
- **Escrita atômica, nunca sobrescrever.** Toda saída é gravada em `*.part`, sincronizada (`fsync`), verificada e só então renomeada com `persist_noclobber`. Em caso de conflito, `nome (2).ext`.
- **Sem nuvem, sem Adobe, sem telemetria.** Nenhuma foto ou metadado sai do computador.
- **Sem funções fictícias.** Módulos ainda não implementados aparecem desabilitados, com a fase em que chegam.
- **Multiplataforma desde o início.** Windows 10/11, macOS Apple Silicon e Intel. Linux compila e serve como ambiente de desenvolvimento e testes.

```
┌──────────────────────── Interface (React + TS + Tailwind, WebView do Tauri) ───────────────────────┐
│ Dashboard · Library · Culling* · Develop* · Export* · Presets* · Hardware Monitor · Histórico · Config │
└───────────────────────────────▲─────────────────────────────────────────────────▲──────────────────┘
                     invoke (comandos tipados)                         eventos (import://progress…)
┌───────────────────────────────┴──── src-tauri (casca fina) ─────────────────────┴──────────────────┐
│ comandos · estado (catálogo aberto, preferências) · threads de tarefa · diálogos nativos            │
└───────────────────────────────────────────────▲─────────────────────────────────────────────────────┘
┌───────────────────────────────── crates/pf-core (motor, sem UI) ───────────────────────────────────┐
│ catalog (SQLite) · import · formats · metadata · paths (E/S segura) · hardware                       │
│ Planejado: raw (LibRaw) · pipeline (Rayon + wgpu) · color (Little CMS) · encode (libjpeg-turbo) · export │
└──────────────────────────────────────────────────────────────────────────────────────────────────────┘
 * desabilitado até a fase correspondente
```

O motor (`pf-core`) não depende do Tauri: é testável com `cargo test`, reaproveitável em CLI e benchmarks, e a interface nunca toca em pixels nem em arquivos diretamente.

## 2. Estrutura de pastas

```
photoflow-studio/
├── Cargo.toml                 workspace (perfil release com LTO)
├── crates/pf-core/            motor
│   ├── src/catalog/           schema_v1.sql, migrações, consultas, backup
│   ├── src/import.rs          importação paralela (referência ou cópia verificada)
│   ├── src/formats.rs         identificação por conteúdo (magic bytes), não por extensão
│   ├── src/metadata.rs        EXIF + dimensões
│   ├── src/paths.rs           caminhos canônicos, nomes seguros, cópia atômica verificada
│   ├── src/hardware.rs        detecção de CPU/RAM/discos, threads adaptativas, uso ao vivo
│   ├── tests/                 testes de integração com JPEGs reais gerados
│   └── examples/import_bench.rs  benchmark de importação
├── src-tauri/                 app desktop (comandos, estado, capacidades, configuração)
├── src/                       interface React
│   ├── modules/               Welcome, Dashboard, Library, ImportDialog, Hardware, History, Settings
│   ├── components/ui.tsx      primitivos visuais
│   └── lib/                   api.ts (invoke tipado), format.ts
└── docs/ARQUITETURA.md
```

## 3. Escolhas de tecnologia

| Camada | Escolha | Por quê |
|---|---|---|
| Casca desktop | **Tauri 2** | Binário pequeno, WebView nativa (WebView2 / WKWebView), backend em Rust, permissões por capacidade. Electron dobraria o uso de memória sem ganho para o motor. |
| Interface | React 19 + TypeScript + Tailwind 4 | Produtividade; a UI só orquestra, o trabalho pesado fica em Rust. |
| Motor | Rust (edição 2021) | Desempenho previsível, sem GC, segurança de memória em código paralelo. |
| Paralelismo | **Rayon** (pool próprio, tamanho adaptativo) | Paralelismo de dados por arquivo/tile; o pool é separado para não disputar com a UI. |
| Catálogo | **SQLite** via rusqlite (embutido), WAL | Um arquivo, transacional, resistente a queda de energia, backup online. |
| Hash | **BLAKE3** | Muito rápido em CPU moderna; identifica duplicatas e verifica cópias. |
| EXIF | kamadak-exif | Rust puro, só leitura. CR3 fica com o LibRaw (abaixo). |
| GPU (Fase 6) | **wgpu** (Vulkan / Metal / DX12) | Uma base de código para RX 6600 (Vulkan/DX12) e Apple Silicon (Metal), com fallback em CPU. |

## 4. Avaliação das bibliotecas RAW e de imagem (licenças)

| Biblioteca | Função | Licença | Decisão |
|---|---|---|---|
| **LibRaw** | Decodificação RAW (inclui **CR3**), metadados, miniatura embutida | LGPL-2.1 ou CDDL-1.0 | **Escolhida** para decodificação. Uso sob LGPL com **link dinâmico** (DLL/dylib/so empacotada), mantendo o app com código próprio fechado ou aberto à escolha do autor. |
| libvips | Redimensionamento e operações em imagens grandes com pouca memória | LGPL-2.1+ | Candidata para export (Fase 5). Link dinâmico. Avaliar contra implementação própria em Rust + SIMD. |
| Little CMS 2 | Gestão de cor (perfis ICC, sRGB/Display P3/Adobe RGB) | MIT | **Escolhida.** |
| libjpeg-turbo | Codificação JPEG rápida (SIMD) | BSD-3 / IJG / zlib | **Escolhida** para saída JPEG. |
| RawSpeed | Decodificação RAW (darktable) | LGPL-2.1 | Alternativa; menos completa para CR3 em versões estáveis. |
| rawler | Decodificador RAW em Rust | LGPL-2.1 | Acompanhar; ainda não substitui o LibRaw para CR3 com confiança. |
| darktable / RawTherapee | Referência de algoritmos | GPL-3 | **Não copiar código** (contaminaria a licença). Ler artigos e documentação, implementar do zero. |
| Adobe DNG SDK / Camera Raw | — | Proprietário | **Não usar** (regra: sem dependência da Adobe). |

Obrigações práticas da LGPL: bibliotecas em arquivo separado (não estático), aviso de licença e texto da LGPL no instalador, possibilidade de o usuário substituir a DLL. No macOS, as dylibs vão em `Contents/Frameworks` e são assinadas junto com o app.

**Validação antes de construir o motor RAW (Fase 2, bloqueante):** preciso de arquivos **CR3 reais da Canon EOS Rebel SL3 (250D)** em ISO alto e baixo. Critérios: LibRaw abre 100% dos arquivos; metadados batem com a câmera; demosaico sem artefatos visíveis comparado ao JPEG da câmera; tempo de decodificação medido no Ryzen 5 5600G. Sem esses arquivos, a Fase 2 não começa.

## 5. Pipeline de processamento (planejado a partir da Fase 2)

```
CR3 ─► LibRaw (unpack) ─► preto/branco, WB ─► demosaico ─► matriz da câmera → espaço linear de trabalho (float32)
      └► miniatura embutida (preview instantâneo do culling)

linear ─► exposição · tons · curvas · HSL · nitidez · redução de ruído (ordem fixa e versionada)
       ─► transformação de saída (Little CMS) ─► redimensionamento (Lanczos3, em linear)
       ─► nitidez de saída ─► marca d'água ─► codificação (libjpeg-turbo) ─► escrita atômica
```

- Edições são uma **receita versionada** (`edits`, imutável por versão); a mesma receita produz sempre o mesmo resultado.
- Processamento interno em **float32 linear**. Nada de 8 bits no meio do pipeline.
- Paralelismo: um arquivo por thread no export em lote; tiles em paralelo na visualização interativa.
- GPU (Fase 6) acelera estágios por tile com o **mesmo resultado** da CPU (testado por diferença de pixels com tolerância definida).

## 6. Modelo de dados (schema v1)

| Tabela | Conteúdo |
|---|---|
| `folders` | Pastas de origem (caminho canônico) e se são gerenciadas (cópia) ou referenciadas |
| `photos` | Caminho relativo à pasta, formato detectado, hash BLAKE3, EXIF básico, dimensões, nota 0–5, marcação −1/0/1, evento, `missing` |
| `events` | Eventos esportivos (nome, data, local) |
| `import_sessions` | Cada importação: origem, modo, contagens, duração, situação |
| `metadata` | Chave/valor extra por foto (para campos além do EXIF básico) |
| `albums`, `collections`, `collection_photos` | Organização manual (coleção “Favoritas” já criada) |
| `presets`, `edits` | Receitas de revelação; `edits` versionado e imutável |
| `export_profiles`, `export_jobs`, `export_history` | Perfis (4 prontos: Esportivo Full, Instagram 1350 px, Entrega HD 2048 px, Sem marca d’água), fila e histórico |
| `previews` | Cache de pré-visualizações (fora do banco, em disco) |
| `application_settings` | Preferências por catálogo |

Migrações por `PRAGMA user_version`; um catálogo de versão mais nova que o app é recusado (não corrompe). Ao abrir, tarefas que ficaram “em andamento” por fechamento do app são marcadas como **interrompidas**.

## 7. Fase 1: o que está pronto e testado

- Abrir/criar catálogo (`.pfcat`), lembrar o último, fechar.
- **Importação** paralela de pasta ou cartão:
  - **Referenciar** (sem copiar) ou **copiar** para `Biblioteca/AAAA/AAAA-MM-DD/`, com hash verificado após a cópia, data de modificação preservada e nunca sobrescrevendo.
  - Formato identificado pelo **conteúdo** (JPEG, PNG, TIFF, CR3, CR2, outros RAW TIFF); arquivo falso com extensão `.JPG` é rejeitado.
  - Duplicatas por conteúdo ignoradas; reimportação é idempotente; destino dentro da origem é recusado.
  - Progresso ao vivo, cancelamento (fotos já processadas permanecem), relatório com erros por arquivo.
- **Library:** pastas, eventos, duplicatas, busca (nome/câmera/lente), ordenação, lista virtualizada com paginação, seleção múltipla (Shift/Ctrl), teclado (↑↓, Ctrl+A, Tab esconde painéis), painel de informações, atribuir evento, mostrar no disco.
- **Dashboard**, **Histórico**, **Hardware Monitor** (CPU total e por núcleo, memória, memória do app, discos reais).
- **Configurações:** backup consistente e verificado (mantém 10), verificação de integridade, localização de arquivos ausentes (marca, não apaga).

Verificação feita no ambiente de desenvolvimento (Linux, Xeon 4 núcleos):

- 9 testes automatizados do motor passando (EXIF, rejeição de arquivo falso, duplicatas, idempotência, cópia verificada, origem intacta, destino sobreposto, backup/reabertura, cancelamento).
- App real aberto em tela virtual e operado: importação de 402 arquivos (400 importados, 1 duplicata, 1 falso rejeitado), busca, seleção, backup e integridade.
- Benchmark sintético (JPEGs de ~65 KB já em cache): 402 arquivos em 0,17 s. **Não representa um cartão real**: o tempo real será dominado pela leitura do cartão e do tamanho dos CR3 (~25–30 MB). Medir no hardware de referência com `import_bench`.

## 8. Roadmap

| Fase | Entrega |
|---|---|
| 1 | Fundação (este documento) ✅ |
| 2 | Validação LibRaw com CR3 da SL3 → decodificação, miniaturas e cache de previews |
| 3 | Culling: visualização rápida, notas, marcações, comparação, atalhos |
| 4 | Develop: motor não destrutivo, presets |
| 5 | Export + Smart Export Engine: fila, perfis, marca d’água, nomes, escrita atômica |
| 6 | Aceleração por hardware (wgpu), Hardware Monitor completo (GPU), Benchmarks |

## 9. Riscos

| Risco | Mitigação |
|---|---|
| CR3 da SL3 com particularidades (CRX, metadados) | Validação com arquivos reais antes de construir o motor; LibRaw recente |
| Obrigações da LGPL | Link dinâmico, avisos no instalador, processo de build documentado |
| Diferença de cor CPU × GPU | GPU só depois da CPU estar correta; testes de diferença de pixels |
| Desempenho prometido sem medir | Benchmarks reproduzíveis no Ryzen 5 5600G + RX 6600; nenhum número antes disso |
| Corrupção do catálogo | WAL, transações, backup online verificado, verificação de integridade |
| Cartão removido no meio da cópia | Cópia em `.part` + hash; nada parcial vira foto do catálogo; sessão marcada como interrompida |
| Caminhos no Windows (`\\?\`, nomes reservados, 260 caracteres) | Canonicalização sem prefixo UNC, sanitização de nomes reservados |
| Assinatura/notarização (macOS) e SmartScreen (Windows) | Certificados de desenvolvedor antes da distribuição pública |
