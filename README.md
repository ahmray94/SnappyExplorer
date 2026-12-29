# SnappyExplorer

An ultra-fast, ultra-low-resource, zero-clutter Windows 11 File Explorer alternative written in **Rust** with a native **Win32 + Direct2D / DirectWrite** GPU-accelerated interface.

## Highlights (v0.1 – v0.2)
- **Tiny & Fast:** Single standalone executable (~7.7 MB), < 20 MB idle RAM, GPU-rendered virtualized file list, `FindFirstFileExW` (`FIND_FIRST_EX_LARGE_FETCH`) background directory scanner.
- **100% Independent Built-In Preview Panel:** Zero reliance on Windows Preview Handlers, Microsoft Office, Adobe Acrobat, or Edge/WebView2:
  - **Visual Multi-Page PDF Renderer** (`hayro` pure-Rust SIMD rasterizer) with page navigation (`‹ Prev` / `Next ›`, mouse wheel, `[` / `]`) and **Zoom & Pan** (`−` / `100%` / `+`, `Ctrl + Wheel`, click-drag pan).
  - **Native Image Viewer** (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF) with Zoom & Pan rendered directly to GPU `ID2D1Bitmap`.
  - **Syntax-Highlighted Code & Markdown Viewer** (DirectWrite color spans + virtualized line-number gutter, zero external grammar bloat).
  - **Office & Archive Inspectors** (`.docx`, `.xlsx`, `.pptx`, `.odt`, `.zip`).
  - **Streaming Text** (UTF-8 & UTF-16LE, safe on multi-GB logs) and **16-byte Hex Inspector**.
- **Clean Power Features:**
  - **Grid Thumbnail View & Details View** (`Ctrl+2` / `Ctrl+1` or `Grid`/`List` toolbar pill) with bounded async GPU LRU thumbnail cache.
  - **Native Drag & Drop:** Drag files between Dual Panes, into folders, tabs, Quick Access, or Drives (hold `Ctrl` to copy), and drop files directly from Windows Explorer or Desktop (`WM_DROPFILES`).
  - **Dual-Pane Split** (`F3` / `Ctrl+\`) with draggable splitter, `Tab` pane switching, and `F6` / `Shift+F6` copy/move to opposite pane.
  - **Command Palette (`Ctrl+K`)** for zero-clutter keyboard access to every command and quick jump.
  - **Live Auto-Refresh** via kernel-event `FindFirstChangeNotificationW` (0% idle CPU).
  - **Windows Explorer-Style Columns:** Live resize, double-click auto-fit, drag-to-reorder, and persistent layout in `config.toml`.
  - **Tabs & Session Restore** (`Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+T`), **Windows Clipboard (`CF_HDROP`)** interop, Recycle Bin, Dark/Light Windows 11 Mica themes, and a live Performance HUD (`Ctrl+Shift+F12`).

## Modular Crate Architecture
- `crates/snappy-core` — Core models, `VfsProvider` trait, natural sorting, formatting, themes, and config persistence.
- `crates/snappy-fs` — Fast Win32 directory scanner, drive/known-folder discovery, per-tab background worker, and live folder watcher.
- `crates/snappy-shell` — Windows Clipboard (`CF_HDROP`), file operations, Recycle Bin, Properties, Terminal launcher, and RAM telemetry.
- `crates/snappy-preview` — Independent multi-format preview engine (pure-Rust visual PDF, images, Office XML, ZIP, text, hex).
- `crates/snappy-ui` — Native Win32 + Direct2D/DirectWrite renderer, Dual-Pane layout, Command Palette, and input controller.
- `crates/snappy-app` — Thin executable entry point (`snappy-explorer.exe`).

## Build & Run
```powershell
cargo test --workspace
cargo build --release
.\target\release\snappy-explorer.exe
```
