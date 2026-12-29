# SnappyExplorer

An ultra-fast, ultra-low-resource, zero-clutter Windows 11 File Explorer alternative written in **Rust** with a native **Win32 + Direct2D / DirectWrite** GPU-accelerated interface.

## Highlights (v0.1 – v0.3)
- **Tiny & Fast:** Single standalone executable, < 20 MB idle RAM, GPU-rendered virtualized file list, `FindFirstFileExW` (`FIND_FIRST_EX_LARGE_FETCH`) background directory scanner.
- **100% Independent Built-In Preview Panel** (wide-expandable across most of the window): Zero reliance on Windows Preview Handlers, Microsoft Office, Adobe Acrobat, or Edge/WebView2:
  - **Continuous Scrollable Fit-to-Width PDF Viewer** (`hayro` pure-Rust SIMD rasterizer) with on-demand bounded page caching, zoom/pan (`Ctrl + Wheel`), and live page indicator.
  - **Native Image Viewer** (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF) with Zoom & Pan rendered directly to GPU `ID2D1Bitmap`.
  - **Syntax-Highlighted Code & Markdown Viewer** (DirectWrite color spans + virtualized line-number gutter, 50+ languages).
  - **Office, Documents & Tables:** `.docx`/`.docm`, `.doc`, `.rtf`, `.xlsx`/`.xlsm`, `.pptx`/`.pptm`, `.odt`/`.ods`/`.odp`, `.csv`/`.tsv`, `.epub`.
  - **Archives, Shortcuts, Media & Binaries:** `.zip`/`.jar`/`.apk`/`.msix`/`.nupkg`/`.whl`, `.lnk`, WAV/MP3/FLAC/MP4/MOV metadata, streaming UTF-8/UTF-16 text, and Windows PE + Hex inspector.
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
- `crates/snappy-ui` — Native Win32 + Direct2D/DirectWrite renderer, Dual-Pane & Grid layouts, Command Palette, and input controller.
- `crates/snappy-app` — Thin executable entry point (`snappy-explorer.exe`) with dynamic icon/manifest/version resource embedding.

## Build & Run
```powershell
cargo test --workspace
cargo build --release
.\target\release\snappy-explorer.exe
```
