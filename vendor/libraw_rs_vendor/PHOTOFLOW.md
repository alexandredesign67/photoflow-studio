# Cópia local de libraw_rs_vendor 1.0.0

Cópia do crate `libraw_rs_vendor` 1.0.0 (LibRaw 0.21.1), usada via `[patch.crates-io]`.

Única alteração: `build.rs`. O original passa flags de GCC (`-Wno-*`, `-pthread`) que o
compilador da Microsoft (MSVC) recusa, e não define `LIBRAW_NODLL` para link estático.
Nenhum arquivo do LibRaw (`libraw/`) foi modificado; continuam sob CDDL-1.0
(ver `libraw/LICENSE.CDDL` e `libraw/COPYRIGHT`).
