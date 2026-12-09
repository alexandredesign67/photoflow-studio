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
│ catalog (SQLite) · import · formats · metadata · paths (E/S segura) · hardware · raw (LibRaw) · previews │
│ develop · export · jpeg (libjpeg-turbo) · Planejado: GPU (wgpu) · color (Little CMS)                   │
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
│   ├── src/metadata.rs        EXIF + dimensões (CR3: caixas CMT1/CMT2 e prévia PRVW)
│   ├── src/raw.rs             LibRaw: abrir da memória, metadados, JPEG embutido, revelação
│   ├── src/previews.rs        cache de prévias (2048 px e 360 px), geração em segundo plano
│   ├── src/paths.rs           caminhos canônicos, nomes seguros, cópia atômica verificada
│   ├── src/hardware.rs        detecção de CPU/RAM/discos, threads adaptativas, uso ao vivo
│   ├── tests/                 integração: JPEGs gerados + CR3 reais (PF_RAW_SAMPLES)
│   └── examples/              import_bench, preview_bench, raw_validate, meta_probe
├── src-tauri/                 app desktop (comandos, estado, fila de prévias, capacidades)
├── src/                       interface React
│   ├── modules/               Welcome, Dashboard, Library, ImportDialog, Hardware, History, Settings
│   ├── components/ui.tsx      primitivos visuais
│   └── lib/                   api.ts (invoke tipado), format.ts
└── docs/                    ARQUITETURA.md, licencas/ (LibRaw CDDL-1.0)
└── vendor/libraw_rs_vendor/   LibRaw 0.21.1 sem alterações; só o build.rs ajustado para MSVC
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
| EXIF | kamadak-exif | Rust puro, só leitura. No CR3, o EXIF é lido direto das caixas `CMT1`/`CMT2` do contêiner (sem abrir o RAW inteiro). |
| GPU (Fase 6) | **wgpu** (Vulkan / Metal / DX12) | Uma base de código para RX 6600 (Vulkan/DX12) e Apple Silicon (Metal), com fallback em CPU. |

## 4. Avaliação das bibliotecas RAW e de imagem (licenças)

| Biblioteca | Função | Licença | Decisão |
|---|---|---|---|
| **LibRaw** 0.21.1 | Decodificação RAW (inclui **CR3**), metadados, miniatura embutida | LGPL-2.1 **ou** CDDL-1.0 (à escolha) | **Escolhida e validada.** Usada sob **CDDL-1.0**, compilada **estaticamente** (crate `libraw_rs_vendor`): um único executável, sem DLL/dylib para assinar e empacotar. |
| libvips | Redimensionamento e operações em imagens grandes com pouca memória | LGPL-2.1+ | Candidata para export (Fase 5). Link dinâmico. Avaliar contra implementação própria em Rust + SIMD. |
| Little CMS 2 | Gestão de cor (perfis ICC, sRGB/Display P3/Adobe RGB) | MIT | **Escolhida.** |
| libjpeg-turbo 3.1 | Decodificação e codificação JPEG rápidas (SIMD) | IJG + BSD-3 (SIMD em zlib) | **Em uso.** Compilada estaticamente pela crate `turbojpeg` (precisa de CMake e NASM no build). Licenças em `docs/licencas/libjpeg-turbo-*`, a incluir no instalador e na tela Sobre. |
| fast_image_resize 6 | Redimensionamento com SIMD (AVX2/SSE4.1/NEON) | MIT / Apache-2.0 | **Em uso** no export e nas prévias. |
| RawSpeed | Decodificação RAW (darktable) | LGPL-2.1 | Alternativa; menos completa para CR3 em versões estáveis. |
| rawler | Decodificador RAW em Rust | LGPL-2.1 | Acompanhar; ainda não substitui o LibRaw para CR3 com confiança. |
| darktable / RawTherapee | Referência de algoritmos | GPL-3 | **Não copiar código** (contaminaria a licença). Ler artigos e documentação, implementar do zero. |
| Adobe DNG SDK / Camera Raw | — | Proprietário | **Não usar** (regra: sem dependência da Adobe). |

Por que CDDL e não LGPL: a LGPL exigiria link dinâmico (ou entregar os objetos para relink) para que o usuário possa trocar a biblioteca. A CDDL-1.0 é por arquivo: permite link estático desde que (1) os arquivos do LibRaw continuem sob CDDL, (2) o código-fonte desses arquivos (e de qualquer modificação neles) esteja disponível e (3) o aviso de licença acompanhe o app. Não modificamos o LibRaw; o texto da licença e o copyright estão em `docs/licencas/` e devem ir no instalador e na tela Sobre. O código próprio do PhotoFlow não é afetado.

**Validação do LibRaw com CR3 da SL3 (Fase 2):** feita com 8 arquivos reais da Canon EOS 250D do raw.pixls.us (domínio público, CC0): 4 **RAW** (~26 MB) e 4 **C-RAW** (~14 MB), nas proporções 1:1, 3:2, 4:3 e 16:9, todos ISO 100 com EF 40 mm f/2.8 STM.

| Critério | Resultado |
|---|---|
| LibRaw abre os arquivos | 8/8 (RAW e C-RAW) |
| Metadados (câmera, lente, ISO, exposição, abertura, distância focal, data com fuso, 6000×4000) | Batem com o EXIF da câmera, tanto pelo LibRaw quanto pela leitura direta das caixas CMT1/CMT2 |
| Demosaico (AHD) comparado ao JPEG da câmera | Sem artefatos visíveis. Mais escuro e plano, como esperado: é o sinal linear sem a curva de tons da Canon. A curva é trabalho do Develop (Fase 4). |
| Prévia embutida | Caixa `PRVW`: JPEG 1620×1080 de ~350 KB, lido em poucos ms. Há também um JPEG em tamanho cheio no `mdat` e uma miniatura 160×120. |

**Ainda falta:** arquivos do fotógrafo em **ISO alto** (esporte noturno, ginásio). Os de amostra são todos ISO 100: não dizem nada sobre ruído nem sobre o tempo do redutor de ruído. A validação final depende desses arquivos.

Testes: `tests/raw_samples.rs` roda com `PF_RAW_SAMPLES=<pasta com .CR3>`; o CI baixa duas amostras (RAW e C-RAW) e o executa em Windows, macOS e Linux.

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

## 7. Fase 2: miniaturas e cache de prévias

- Cada foto ganha duas prévias JPEG (qualidade 85): **padrão** (lado maior ≤ 2048 px, usada na visualização ampliada) e **miniatura** (≤ 360 px, usada na grade). Nunca ampliadas além do original.
- Ficam em `"<catálogo> Previews/"`, ao lado do `.pfcat`, em subpastas pelos 2 últimos caracteres do id. Nunca junto dos originais. Registradas na tabela `previews` com o hash do original: se o arquivo mudar, a prévia é refeita.
- Origem da imagem:
  - **CR3**: JPEG da caixa `PRVW` (1620 px). Se não houver rotação, os bytes da câmera são reaproveitados sem recompressão.
  - **Outros RAW**: maior JPEG embutido pelo LibRaw, rotacionado conforme o `flip`.
  - **JPEG/PNG/TIFF**: decodificados com a orientação EXIF aplicada.
- Gerada em segundo plano depois da importação e ao abrir o catálogo, num pool próprio com o número de threads sugerido pelo Hardware Monitor. Cancelável, escrita atômica (`.part` → nome final). Erro em um arquivo é registrado sem parar os demais.
- A interface carrega as imagens direto do disco (protocolo `asset:` do Tauri, liberado só para a pasta de prévias do catálogo aberto). Nenhuma imagem passa pelo IPC.
- Library: grade virtualizada com miniaturas, alternância grade/lista, visualização ampliada (Enter/Espaço/duplo clique, ← → navega, Esc fecha) com EXIF, e indicador "Prévias x/y" no topo.

Medições no ambiente de desenvolvimento (Xeon 4 núcleos, build release, arquivos já no cache de disco). **Não representam o Ryzen 5 5600G nem um cartão SD**: servem só para comparar versões do código.

| Operação | Tempo |
|---|---|
| Prévias de CR3 da SL3 (via `PRVW`) | ~26 ms por foto em 1 thread; 8 fotos em 0,10 s com 3 threads |
| Prévias de 408 arquivos mistos (8 CR3 + 400 JPEG) | 8,9 s |
| Revelação completa LibRaw AHD (6000×4000, 16 bits) | ~2,1 s por foto, 1 thread |

Ferramentas: `cargo run --release -p pf-core --example preview_bench <catálogo>` e `--example raw_validate <pasta>`.

**Remover pasta do catálogo** (Library: ícone ao passar o mouse na pasta ou clique com o botão direito). A confirmação mostra quantas fotos saem e quantas têm edição ou marcação (estrelas, seleção, rótulo), que se perdem. Numa transação, as fotos e tudo ligado a elas (edições, metadados, prévias, histórico de exportação) saem do catálogo, e o cache de prévias delas é apagado. **Os arquivos da pasta nunca são tocados**; importar de novo traz as fotos (sem as edições). A remoção é recusada durante uma importação ou se fotos da pasta estão numa exportação não concluída.

## 8. Fase 3: Culling (triagem)

Módulo **Culling**: prévia grande, tira de miniaturas e controle só pelo teclado.

| Tecla | Ação |
|---|---|
| ← → (ou ↑ ↓), Home, End | navegar |
| P / X / U | selecionar / rejeitar / limpar marcação |
| 0–5 | estrelas (0 tira a nota) |
| C | comparar: fixa a foto atual à esquerda e navega à direita |
| Z ou espaço | ver a prévia em tamanho real (é a prévia da câmera, não o RAW revelado) |
| A | liga/desliga “avançar automaticamente” depois de marcar |
| Ctrl+Z | desfazer (até 100 passos na sessão) |

- Escopo: catálogo inteiro, um evento ou uma pasta. Filtros: Todas, Sem marcação, Selecionadas, Rejeitadas, Sem estrelas, ★ N+; contagens ao vivo.
- Gravação imediata no catálogo (`set_rating`/`set_flag`, em transação; só altera linhas que mudaram). O arquivo original nunca é tocado.
- Ao filtrar por “Sem marcação”, a foto marcada continua na tira até trocar o filtro, para a triagem não pular fotos.
- As duas prévias seguintes e a anterior são pré-carregadas.
- Library mostra estrelas e marcação nas miniaturas.
- Ainda não grava XMP/estrelas no arquivo (fica no catálogo); exportar notas para o Lightroom entra na Fase 5.

Verificado no app real (tela virtual): marcar, estrelas, desfazer, comparar, zoom e filtros, com contagens corretas. Teste automatizado `culling_marks_persist_and_filter`.

## 9. Fase 4: Develop (revelação não destrutiva) e presets

**Motor** (`crates/pf-core/src/develop.rs`):

1. RAW: LibRaw demosaica e entrega **RGB linear** (primárias sRGB, balanço de branco da câmera, sem curva gama, 65535 = saturação). Para edição, metade da resolução do sensor reduzida a 2048 px no lado maior. JPEG/PNG/TIFF: decodificados e convertidos para linear.
2. Ajustes em ponto flutuante no espaço linear: temperatura/matiz **relativos** ao balanço da câmera (não é escala Kelvin), exposição (EV), curva tonal em stops a partir do cinza médio (contraste, realces, sombras, brancos, pretos), vibração e saturação.
3. RAW: compressão suave acima de 85% para os realces não cortarem seco. Codificação sRGB 8 bits + histograma RGB.
4. Com tudo zerado, JPEG/PNG/TIFF saem idênticos ao original (teste). RAW usa **perfil neutro**: exposição base +1,5 EV e contraste base 1,25, calibrados nas 8 amostras da SL3 para aproximar os percentis 5/50/95 de brilho do JPEG da câmera (erro RMS ~11 níveis de 255; `--example develop_probe`). As cores ficam mais neutras que o estilo de imagem da Canon, que não é reproduzido.

**Edição não destrutiva:** cada gravação é uma linha nova e imutável em `edits` (versão 1, 2, 3…); `photos.current_edit_version` aponta para a atual. Restaurar uma versão antiga cria uma versão nova (o histórico nunca é reescrito). Ajustes iguais aos atuais não criam versão. Os parâmetros são JSON com `version` (formato 1).

**Prévias:** ao gravar, miniatura e prévia padrão são refeitas a partir da revelação, com nome por versão (`…-t-v3.jpg`), e as antigas apagadas. Library, Culling e a tira passam a mostrar a foto editada.

**Interface:** controles com antes/depois (`\`), desfazer (Ctrl+Z, um passo por gesto), copiar/colar ajustes (Ctrl+Shift+C/V), duplo clique zera um controle, histórico de versões, presets (criar a partir da foto atual, aplicar, excluir, importar do Lightroom, exportar) e "Sincronizar com a tira" (mesmos ajustes para as fotos do filtro, prévias refeitas em segundo plano). Cada preset tem "Aplicar a todas" (as fotos do filtro, ou só as selecionadas), com confirmação; dá para voltar pelo histórico de cada foto. As prévias de JPEG são refeitas pelo caminho rápido do export (decodificação reduzida + LUT), em todas as threads: 2000 fotos em ~92 s no Xeon de 4 vCPU (antes ~4,5 min). Gravação automática 0,7 s depois do último ajuste e ao trocar de foto.

**Medido** (Xeon 4 núcleos do ambiente de desenvolvimento, build release, CR3 da SL3):

| Etapa | Tempo |
|---|---|
| Abrir o RAW para edição (LibRaw meia resolução + redução) | 0,55–0,72 s (a primeira leitura do disco pode chegar a ~2 s) |
| Revelar 2048×1367 com os ajustes | 20–30 ms |
| Codificar JPEG para a tela | 50–80 ms |
| Sincronizar 407 fotos (7 CR3 + 400 JPEG pequenos), app em dev | < 1 min |

**Fase 4b (segunda etapa do Develop)**, pensada primeiro para **JPEG** (o fluxo principal do fotógrafo; RAW é ocasional):

| Recurso | Como funciona |
|---|---|
| Zoom 1:1 | Clique na foto ou tecla Z. O original em resolução total fica em memória (JPEG 24 MP ≈ 72 MB) e só a região visível é revelada, com todos os ajustes; arraste para mover |
| Curva de tons | Pontos sobre os valores sRGB (como o olho vê), curva geral RGB e uma por canal R/G/B; interpolação monotônica (a curva nunca volta entre pontos) |
| Misturador HSL | Matiz, saturação e luminância de 8 faixas (vermelho, laranja, amarelo, verde, azul-piscina, azul, púrpura, magenta) em OKLCh; cada cor se mistura com as vizinhas e cinzas não são afetados |
| Correção de cores | Rodas de sombras, tons médios, realces e global (cor + intensidade + luminância), mesclagem e equilíbrio, em OKLab |
| Nitidez | Intensidade, raio, detalhe (controle de halos) e máscara (só bordas), na luminância |
| Redução de ruído | Luminância (filtro guiado, preserva bordas) com detalhe e contraste; cor (suavizada guiada pela luminância, em meia resolução) com detalhe e suavidade. Filtro clássico, não IA |

Nitidez e ruído têm raios definidos na **resolução total**: na tela reduzida o efeito é proporcionalmente menor (como na foto de fato reduzida); para julgar, use o 1:1. Na exportação são aplicados no tamanho final.

**Medido** (Xeon 4 núcleos, release, JPEG 6024×4020 q92; `--example develop_bench`):

| Etapa | Tempo |
|---|---|
| Abrir JPEG para edição (2048 px) | ~0,42 s |
| Revelar 2048 px, ajustes básicos | ~15 ms |
| Revelar 2048 px com tudo ligado (curva, HSL, cores, nitidez, ruído) | ~270 ms |
| Carregar resolução total para o 1:1 | ~0,16 s (uma vez por foto) |
| Revelar região 1:1 de 1600×900 com tudo ligado | ~170 ms |
| Foto inteira em 100% com tudo (exportação) | ~2,4 s |

O que pesa é a redução de ruído (~130 ms em 2048 px) e o HSL (~60 ms). Ainda não medido no Ryzen 5 5600G (6 núcleos/12 threads).

**Importar e exportar presets** (`pf-core/src/presets_io.rs`), botões no painel Presets do Develop:

| Formato | O que acontece |
|---|---|
| Lightroom / Camera Raw `.xmp` (processo 2012+) | Lido com `roxmltree` (sem DTD). Convertidos: exposição, contraste, realces, sombras, brancos, pretos, vibração, saturação, temperatura/matiz incrementais (os do JPEG), curva de pontos (geral e R/G/B), HSL das 8 cores, correção de cores e divisão de tons, nitidez e redução de ruído. P&B vira saturação −100 |
| Lightroom antigo `.lrtemplate` | Tabela Lua lida por um analisador próprio e limitado (só dados, nada é executado); mesma conversão |
| PhotoFlow `.pfpreset` | JSON com os ajustes exatos; exportação com escrita atômica |

O motor é outro, então um preset do Lightroom fica **parecido, não idêntico**. O que o PhotoFlow não tem (claridade, textura, desembaçar, vinheta, granulação, calibração, perfis de câmera/criativos, lente, recorte, máscaras, curva paramétrica, balanço em Kelvin do RAW) aparece no relatório da importação, por preset; nada é descartado em silêncio. Um arquivo inválido não impede os outros; nome repetido no mesmo grupo ganha " (2)". Os arquivos de origem só são lidos. Presets aparecem agrupados pelo grupo do Lightroom.

Ainda **não** existe: recorte/endireitar, correção de lente, máscaras locais e "Refinar saturação" da curva. O zoom do Culling continua sendo a prévia de 2048 px.

## 10. Fase 5: Exportação

**Motor** (`crates/pf-core/src/export.rs`). Cada foto é revelada **a partir do original** com a edição atual.

- **JPEG (caminho rápido, o fluxo principal):** libjpeg-turbo decodifica já reduzido pela escala do DCT (1/2, 1/4… escolhe a menor que ainda tenha pelo menos o tamanho final), redimensionamento Lanczos3 com SIMD em sRGB 8 bits até o tamanho final, revelação **no tamanho final** por uma tabela 3D (LUT 65³ calculada com a fórmula exata e interpolação tetraédrica; diferença máxima de 3 níveis em 255, média 0,03, teste `lut3_render_matches_exact_render`), depois nitidez/ruído do Develop, nitidez de saída (em faixas de 32 linhas), marca d'água e codificação libjpeg-turbo (4:4:4 de q90 para cima, 4:2:0 abaixo).
- **RAW e outros formatos:** caminho antigo, em ponto flutuante linear: resolução total ou, se a saída couber em metade do sensor, meia resolução.

O limite "até N K" usa busca por interpolação (aceita entre 95% e 100% do limite), em geral 2–3 codificações em vez de 7.

**Perfil** (`export_profiles`, JSON):

| Grupo | Opções |
|---|---|
| Dimensionamento | Redimensionar para ajustar: aresta longa, aresta curta, largura ou altura, em pixels; "Não ampliar"; resolução em ppi (só informa o tamanho de impressão no arquivo, não muda os pixels) |
| Nitidez da saída | Tela, papel fosco ou papel brilhante × baixa, padrão ou alta. Máscara de nitidez só na luminância, com limiar para não realçar o ruído de áreas lisas |
| Arquivo | JPEG, qualidade 10–100, limitar tamanho do arquivo a N K (busca binária da maior qualidade que cabe; erro claro se nem a qualidade 10 couber) |
| Metadados | EXIF (câmera, lente, exposição, data), autor e direitos autorais (campos IPTC Core gravados em XMP), estrelas e evento (XMP). GPS nunca é gravado |
| Nome | Padrão com `{original}` `{seq}` `{date}` `{time}` `{event}` `{camera}` `{rating}`; caracteres e nomes proibidos no Windows são trocados |

Quatro perfis vêm prontos (Esportivo Full, Entrega HD, Instagram, Sem marca d'água); podem ser editados, não excluídos. Marca d'água (PNG com transparência, 9 posições, tamanho, opacidade, margem) e autoria ficam no catálogo, com prévia ao vivo.

**Fila:** cada trabalho guarda uma cópia do perfil e o estado de cada foto. Um trabalho por vez; usa **todas as threads lógicas** da CPU (12 no Ryzen 5 5600G), limitadas pela memória livre (estimativa por foto: RAW 0,8 GB em resolução total / 0,25 GB em meia; JPEG 0,3 GB em resolução total / 0,15 GB reduzido). A fila mostra fotos por segundo, tempo restante e, no fim, a duração e a média. Pausar, cancelar, retomar (as prontas não são refeitas); se o app fechar no meio, o trabalho fica "interrompido" e pode ser retomado.

**Gravação segura:** arquivo temporário na pasta de destino, `fsync`, renomeação **sem sobrescrever** (nome existente ganha " (2)"); permissão 0644 no Linux/macOS. Os originais nunca são abertos para escrita.

**Exportação inteligente:** opção de pular fotos já exportadas para a mesma pasta com a mesma edição e a mesma configuração (perfil + marca d'água + autoria), cujo arquivo ainda existe.

**Medido em JPEG** (Xeon 4 vCPU do ambiente de desenvolvimento, build release, JPEG 6000×4000 de ~11 MB, ajustes básicos + nitidez de saída; `--example export_bench`):

| Perfil | 1 thread, por foto | 4 threads | 2000 fotos (projetado) |
|---|---|---|---|
| Aresta longa 3450, nitidez tela | ~0,32 s (antes ~0,95 s) | 12,2 fotos/s (antes ~3,5) | ~2 min 45 s |
| Aresta longa 2048, q90 | — | 27,8 fotos/s | ~72 s |
| Aresta longa 1350 | — | 42 fotos/s | ~48 s |

Custo por foto em 3450 px, 1 thread (`--example export_stages`): decodificar ~100 ms (o limite agora; é a decodificação de entropia do JPEG, não paraleliza dentro de uma foto), redimensionar ~45 ms, revelar ~118 ms, nitidez ~55 ms, codificar ~18 ms. No app, 408 fotos de teste (a maioria 1600 px) saíram em 12 s (32,8 fotos/s).

**Com nitidez e redução de ruído da Revelação** (caso típico de preset do Lightroom: nitidez 40, ruído de luminância 20, ruído de cor 25; `PF_DETALHE=1 --example export_bench`). Esses filtros agora rodam em faixas de 128 linhas com margem (resultado idêntico ao da imagem inteira, teste `bands_match_whole_image`), com buffers reaproveitados por thread e o desfoque horizontal em 8 linhas intercaladas (`--example detail_bench`: ~1,1 s → ~0,2–0,3 s por foto em 3450 px, 1 thread):

| Perfil | Antes | Agora (4 threads) |
|---|---|---|
| Aresta longa 3450, nitidez tela | 2,5 fotos/s | 6,1 fotos/s |
| Aresta longa 2048 | 7,5 fotos/s | 15,8 fotos/s |
| Aresta longa 1350 | — | 28,3 fotos/s |
| Resolução total | — | 2,1 fotos/s |

**No Ryzen 5 5600G** (6 núcleos/12 threads, mais rápido por núcleo que este Xeon) espera-se cerca de 2,5–3× estes números, mas **não foi medido**: a fila mostra fotos/s para conferir. Disco: SSD é recomendado; com 11 MB por foto, 2000 fotos são ~22 GB de leitura.

**RAW** (CR3 da SL3, 1 thread por foto, caminho antigo): resolução total q92 ~2,9 s; 2048 px ~0,70 s; 3450 px com nitidez ~2,9 s.

**GPU:** ainda não usada (Fase 6). Com o caminho acima o gargalo é a decodificação JPEG, que roda na CPU em qualquer programa; a GPU ajuda em filtros pesados (redução de ruído, HSL) em resolução alta.

**Ainda não existe:** TIFF/PNG/DNG de saída, espaços de cor além de sRGB (Display P3, Adobe RGB), 16 bits, saída HDR, marca d'água de texto, tamanho em cm/polegadas e perfis ICC embutidos (o arquivo é sRGB sem ICC, que navegadores e redes sociais tratam como sRGB).

## 11. Fase 1: o que está pronto e testado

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

## 12. Roadmap

| Fase | Entrega |
|---|---|
| 1 | Fundação (este documento) ✅ |
| 2 | Validação LibRaw com CR3 da SL3 → decodificação, miniaturas e cache de previews ✅ (falta validar com ISO alto do fotógrafo) |
| 3 | Culling: visualização rápida, notas, marcações, comparação, atalhos ✅ |
| 4 | Develop: motor não destrutivo, presets ✅ (primeira etapa: tom e cor; recorte, HSL, nitidez e ruído pendentes) |
| 5 | Export + Smart Export Engine: fila, perfis, marca d’água, nomes, escrita atômica ✅ |
| 4b | Develop, segunda etapa: zoom 1:1, curva de tons, HSL, correção de cores, nitidez, redução de ruído ✅ |
| 6 | Aceleração por hardware (wgpu), Hardware Monitor completo (GPU), Benchmarks |

## 13. Riscos

| Risco | Mitigação |
|---|---|
| CR3 da SL3 com particularidades (CRX, metadados) | Validação com arquivos reais antes de construir o motor; LibRaw recente |
| Obrigações de licença do LibRaw | Uso sob CDDL-1.0 sem modificações; licença e copyright em `docs/licencas/`, a incluir no instalador e na tela Sobre |
| Diferença de cor CPU × GPU | GPU só depois da CPU estar correta; testes de diferença de pixels |
| Desempenho prometido sem medir | Benchmarks reproduzíveis no Ryzen 5 5600G + RX 6600; nenhum número antes disso |
| Corrupção do catálogo | WAL, transações, backup online verificado, verificação de integridade |
| Cartão removido no meio da cópia | Cópia em `.part` + hash; nada parcial vira foto do catálogo; sessão marcada como interrompida |
| Caminhos no Windows (`\\?\`, nomes reservados, 260 caracteres) | Canonicalização sem prefixo UNC, sanitização de nomes reservados |
| Assinatura/notarização (macOS) e SmartScreen (Windows) | Certificados de desenvolvedor antes da distribuição pública |
