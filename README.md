# PhotoFlow Studio

App desktop local para fluxo de fotografia esportiva: importação, organização, culling, revelação RAW não destrutiva e exportação em alto volume.
Windows 10/11 e macOS (Apple Silicon e Intel). Tudo roda no computador: nenhuma foto vai para a nuvem e não há dependência da Adobe.

**Estado:** Fase 1 (Fundação) pronta. Fase 2 em andamento: LibRaw validado com CR3 reais da SL3 (RAW e C-RAW), miniaturas e cache de prévias na Library. Falta validar com CR3 do fotógrafo em ISO alto. Fase 3 (Culling) pronta: triagem pelo teclado com estrelas, selecionar/rejeitar, comparar e filtros. Fase 4 (Develop) com motor próprio de revelação não destrutiva (tom e cor), histórico de versões e presets (inclusive importados do Lightroom: `.xmp` e `.lrtemplate`, conversão aproximada com relatório do que ficou de fora). Fase 4b: zoom 1:1, curva de tons, HSL, correção de cores, nitidez e redução de ruído, pensados primeiro para JPEG. Fase 5 (Export) pronta: perfis com aresta longa, nitidez de saída, limite de tamanho, marca d'água, nomes automáticos e fila com pausa e retomada. JPEG com libjpeg-turbo (decodificação reduzida pelo DCT), redimensionamento SIMD e revelação por tabela 3D em todas as threads: ~28 fotos/s em 2048 px num Xeon de 4 vCPU; a fila mostra fotos/s. Presets com "Aplicar a todas". Interface toda em português.
Veja a arquitetura, a avaliação de bibliotecas e o roadmap em [`docs/ARQUITETURA.md`](docs/ARQUITETURA.md).

## Desenvolvimento

Pré-requisitos: Node.js 20+, Rust estável e os [pré-requisitos do Tauri](https://tauri.app/start/prerequisites/) do seu sistema (WebView2 no Windows; Xcode Command Line Tools no macOS), além de **CMake** e **NASM** para compilar a libjpeg-turbo (Windows: `choco install nasm cmake`; macOS: `brew install nasm cmake`; Linux: `apt install nasm cmake`).

```bash
npm install
npm run tauri dev
```

Testes do motor:

```bash
cargo test -p pf-core
```

Benchmark de importação (use um cartão ou pasta real):

```bash
cargo run --release -p pf-core --example import_bench -- <origem> <catalogo.pfcat> --copy <destino>
```

Build de distribuição:

```bash
npm run tauri build
```

## Garantias

- Arquivos originais nunca são modificados.
- Toda gravação é atômica (temporário + verificação + renomear), sem sobrescrever.
- Catálogo SQLite com backup verificado e verificação de integridade.
