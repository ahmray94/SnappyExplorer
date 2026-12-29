# SnappyExplorer

An ultra-fast, ultra-low-resource, zero-clutter Windows 11 File Explorer alternative written in **Rust** with a native **Win32 + Direct2D / DirectWrite** GPU-accelerated interface.

## Highlights (v0.1 – v0.6)
- **Tiny & Fast:** Single standalone executable, < 20 MB idle RAM, GPU-rendered virtualized file list, `FindFirstFileExW` (`FIND_FIRST_EX_LARGE_FETCH`) background directory scanner.
- **100% Independent Built-In Preview Panel** (wide-expandable across most of the window): Zero reliance on Windows Preview Handlers, Microsoft Office, Adobe Acrobat, or Edge/WebView2:
  - **Continuous Scrollable Fit-to-Width PDF Viewer** (`hayro` pure-Rust SIMD rasterizer) with on-demand bounded page caching, zoom/pan (`Ctrl + Wheel`), and live page indicator.
  - **Native Image Viewer** (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF) with Zoom & Pan rendered directly to GPU `ID2D1Bitmap`.
  - **Syntax-Highlighted Code & Markdown Viewer** (DirectWrite color spans + virtualized line-number gutter, 50+ languages).
  - **Office, Documents & Tables:** `.docx`/`.docm`, `.doc`, `.rtf`, `.xlsx`/`.xlsm`, `.pptx`/`.pptm`, `.odt`/`.ods`/`.odp`, `.csv`/`.tsv`, `.epub`.
  - **Archives, Shortcuts, Media & Binaries:** `.zip`/`.jar`/`.apk`/`.msix`/`.nupkg`/`.whl`, `.lnk`, WAV/MP3/FLAC/MP4/MOV metadata, streaming UTF-8/UTF-16 text, and Windows PE + Hex inspector.
- **v0.6 Built-In Pro Utilities Suite (`snappy-tools`):** All lazy-loaded via Command Palette (`Ctrl+K`) or right-click menu:
  - **Advanced Batch Renamer (`Ctrl+R`):** Live before/after diff table, regex & case-insensitive replace, prefix/suffix, counter & metadata tokens (`{n}`, `{name}`, `{ext}`, `{parent}`), case transforms, conflict detection, 2-phase cyclic rename, and 1-click Undo.
  - **Interactive GPU Disk Space Treemap (`Alt+D`):** Squarified visual treemap with hover percentages and click-to-drill-down navigation.
  - **Duplicate File Finder (BLAKE3):** 3-stage pipeline (Size → 4 KB partial BLAKE3 → Full BLAKE3), Auto-Mark duplicates, and safe Recycle Bin cleanup.
  - **Folder Compare & Sync:** Side-by-side Left vs Right diff with 1-click `Sync Left → Right`.
  - **Checksum & Hash Suite:** Single-pass streaming CRC32, MD5, SHA-256, and BLAKE3 digests with copy buttons and live hash verification.
  - **Virtual Color Labels:** Persistent Red / Orange / Yellow / Green / Blue / Purple tags rendered inline across Details and Grid views (`tags.toml`).
- **v0.3 Search & Folder Analysis:**
  - **Recursive Power Search (`Ctrl+Shift+F`):** Cancellable deep search with `ext:pdf,rs`, `size:>10mb`, `content:keyword`, `is:dir`/`is:file` filters and right-click `"Open Containing Folder"`.
  - **Flat View / Branch View (`Ctrl+Shift+B`):** Flatten all nested files under a directory into one sortable list.
  - **Inline Folder Sizes & WizTree-Style Size Bars (`Alt+S`):** Opt-in background recursive folder size calculation with proportional visual bars.
- **Clean Power Features & Auto-Update:**
  - **Grid Thumbnail View & Details View** (`Ctrl+2` / `Ctrl+1`) with bounded async GPU LRU thumbnail cache.
  - **Native Drag & Drop** (internal & external `WM_DROPFILES`), **Dual-Pane Split (`F3`)**, **Command Palette (`Ctrl+K`)**, **Collapsible Left Sidebar (`Ctrl+B`)**, **Live Folder Auto-Refresh**, **Resizable/Reorderable Columns**, **Tabs & Session Restore**, and **1-Click Native WinHTTP Auto-Updater** backed by automated WiX v5 `.msi` GitHub Releases.

## Modular Crate Architecture
- `crates/snappy-core` — Core models, `VfsProvider` trait, natural sorting, formatting, themes, and config persistence.
- `crates/snappy-fs` — Fast Win32 directory scanner, drive/known-folder discovery, per-tab background worker, and live folder watcher.
- `crates/snappy-index` — Power search query parser, cancellable recursive search & Flat View engine, and streaming inline folder-size calculator.
- `crates/snappy-shell` — Windows Clipboard (`CF_HDROP`), file operations, Recycle Bin, Properties, Terminal launcher, RAM telemetry, and native WinHTTP auto-updater.
- `crates/snappy-preview` — Independent multi-format preview engine (pure-Rust visual PDF, images, Office XML/RTF/CSV/EPUB/Media, syntax highlighting, thumbnails).
- `crates/snappy-tools` — Built-in pro utilities suite (Batch Renamer, BLAKE3 Duplicate Finder, Disk Space Treemap, Folder Compare & Sync, Checksum/Hash Suite, persistent Color Labels).
- `crates/snappy-ui` — Native Win32 + Direct2D/DirectWrite renderer, Dual-Pane & Grid layouts, Command Palette, Pro Tool modals, and input controller.
- `crates/snappy-app` — Thin executable entry point (`snappy-explorer.exe`) with dynamic icon/manifest/version resource embedding.

## Build & Run
```powershell
cargo test --workspace
cargo build --release
.\target\release\snappy-explorer.exe
```
