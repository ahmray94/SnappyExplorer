# SnappyExplorer

An ultra-fast, ultra-low-resource, zero-clutter Windows 11 File Explorer alternative written in **Rust** with a native **Win32 + Direct2D / DirectWrite** GPU-accelerated interface.

## Highlights (v1.1.0)
- **v1.1.0 Daily-Driver QoL Upgrades:**
  - **Smart `F2` Rename & Full Input Editing:** Pre-selects only the filename stem (`report` in `report.pdf`, leaving extensions intact), plus full UTF-8 caret navigation (`Left`/`Right`/`Home`/`End`), `Shift` selection, `Delete`, `Ctrl+A`, and `Ctrl+V` across Address Bar, Rename, Filter, Search, and Preview Find.
  - **Marquee Box Selection & Type-Ahead Quick Jump:** Drag empty space in Details or Grid view to rubber-band select multiple files; start typing letters directly in the file list to jump immediately.
  - **Pinned Sidebar Folders, Middle-Click Tabs & Recent Folders (`Ctrl+P`):** Pin/unpin favorite folders right in the sidebar, middle-click folders/breadcrumbs/drives to open in new tabs, right-click tabs for *Duplicate* / *Close Other Tabs*, and fuzzy-jump recent folders with `Ctrl+P`.
  - **Unified Async Transfers & Background Archives:** `Ctrl+V` paste now routes through the non-blocking `snappy-transfer` queue (Pause, Throttle, Conflict prompt, BLAKE3, Undo). Archive extract/compress runs on a dedicated background `ArchiveWorker`, and you can **drag files straight out of open `.zip`/`.tar.gz` tabs** to extract them.
  - **Rich Preview Panel QoL:** Structured sticky-header **Table View** for `.csv`/`.tsv`/`.xlsx`, formatted **Markdown Reader** (headings, bullets, quote bars, code blocks), pure-Rust **native SVG preview**, **Copy Preview Text**, **Find in Preview**, **90° GPU Rotate (`R`)**, and **Fit-to-Width / Fit-to-Page** toggle.
  - **Settings Modal (`Ctrl+,`), Shortcuts Cheatsheet (`F1` / `?`), Window State & Single-Instance Tabs:** Live UI/Preview font scaling (`90%–130%`), toggle all preferences in one clean dialog, remember monitor position & maximized state, forward new folder launches as tabs into your open window, and **clickable `[Undo]` toast pills**.
- **Tiny & Fast:** Single standalone executable, < 20 MB idle RAM, GPU-rendered virtualized file list, `FindFirstFileExW` (`FIND_FIRST_EX_LARGE_FETCH`) background directory scanner.
- **100% Independent Built-In Preview Panel** (wide-expandable across most of the window): Zero reliance on Windows Preview Handlers, Microsoft Office, Adobe Acrobat, or Edge/WebView2:
  - **Continuous Scrollable Fit-to-Width PDF Viewer** (`hayro` pure-Rust SIMD rasterizer) with on-demand bounded page caching, zoom/pan (`Ctrl + Wheel`), and live page indicator.
  - **Native Image Viewer** (PNG, JPEG, WebP, GIF, BMP, ICO, TIFF) with Zoom & Pan rendered directly to GPU `ID2D1Bitmap`.
  - **Syntax-Highlighted Code & Markdown Viewer** (DirectWrite color spans + virtualized line-number gutter, 50+ languages).
  - **Office, Documents & Tables:** `.docx`/`.docm`, `.doc`, `.rtf`, `.xlsx`/`.xlsm`, `.pptx`/`.pptm`, `.odt`/`.ods`/`.odp`, `.csv`/`.tsv`, `.epub`.
  - **Archives, Shortcuts, Media & Binaries:** In-memory preview of files inside `.zip`/`.tar`/`.tar.gz`, `.lnk`, WAV/MP3/FLAC/MP4/MOV metadata, streaming UTF-8/UTF-16 text, and Windows PE + Hex inspector.
- **Archive Virtual File System (`snappy-archive`):**
  - Double-click `.zip`, `.tar`, `.tar.gz`, or `.tgz` to **browse directly inside archives** with full breadcrumbs and temp-free in-memory previewing.
  - Right-click **Extract Here**, **Extract to Subfolder**, and **Compress to ZIP** with built-in zip-slip path-traversal protection.
- **Pro Non-Blocking File Transfer Engine (`snappy-transfer`):**
  - Async **Transfer Queue (`Ctrl+J`)** for Paste, Dual-Pane Copy/Move (`F6`/`Shift+F6`), and Drag & Drop.
  - **Pause / Resume / Cancel**, dynamic **MB/s speed throttle** (Unlimited / 50 MB/s / 10 MB/s), interactive **Conflict Resolution** (`Replace`, `Skip`, `Keep Both`, `If Newer` + `All`), **Retry Failed**, and optional post-copy **BLAKE3 integrity verification**.
- **WSL, Network Bookmarks, Developer Mode & Media Quick Actions (`snappy-network`, `snappy-tools`):**
  - Instant zero-hang **WSL distro discovery** (HKCU Registry) and SMB/UNC network bookmarks.
  - Opt-in **Developer Mode** (via `Ctrl+K`): live Git branch pill in the status bar, colored per-file status badges (`M`, `A`, `?`, `D`, `R`, `U`), and **Copy WSL / POSIX / Relative Path** actions.
  - Offline **Media Quick Actions**: batch convert images (`PNG`, `WebP`, `JPEG`) and resize (max 1920px) without extra dependencies.
- **Daily-Driver Polish:**
  - **Miller Columns View (`Ctrl+3`)** cascading Parent → Current → Child Peek alongside **Details (`Ctrl+1`)** and **Grid Thumbnails (`Ctrl+2`)**.
  - **Per-Folder View/Sort Memory** ("Folder Formats" persisted in `config.toml`).
  - **Global Undo / Redo (`Ctrl+Z` / `Ctrl+Y`)** for renames, batch renames, folder/file creation, and moves.
  - **On-Demand Classic Windows Shell Menu (`More Windows Options ▸`)** & **Reveal in Windows Explorer** so 3rd-party extensions (7-Zip, Git, VS Code) are reachable without slowing normal right-clicks.
  - **Automated Folder Rules ("Hazel for Windows")** with `rules.toml`, Downloads presets, Dry-Run Preview, and 1-click organize.
  - **Optional Reversible Default File Manager (HKCU)** & **Opt-In NTFS USN Journal Fast Search Path** with seamless non-elevated fallback.
- **Built-In Pro Utilities Suite (`snappy-tools`):**
  - **Advanced Batch Renamer (`Ctrl+R`)**, **GPU Disk Space Treemap (`Alt+D`)**, **3-Stage BLAKE3 Duplicate Finder**, **Folder Compare & Sync**, **Single-Pass Checksums (CRC32/MD5/SHA-256/BLAKE3)**, and **Persistent Color Labels (`tags.toml`)**.
- **Search, Navigation & Auto-Update:**
  - **Recursive Power Search (`Ctrl+Shift+F`)**, **Flat View (`Ctrl+Shift+B`)**, **Inline Folder Sizes (`Alt+S`)**, **Dual-Pane Split (`F3`)**, **Command Palette (`Ctrl+K`)**, **Collapsible Sidebar (`Ctrl+B`)**, **Tabs & Session Restore**, **WiX v5 `.msi` Installer**, **WinGet Manifests**, and **1-Click Native WinHTTP Auto-Updater**.

## Modular Crate Architecture (11 Crates)
- `crates/snappy-core` — Core models, `VfsProvider` trait, natural sorting, formatting, themes, and config/folder-format persistence.
- `crates/snappy-archive` — Pure-Rust Virtual File System for `.zip`, `.tar`, `.tar.gz`/`.tgz` browsing, extraction (zip-slip safe), and compression.
- `crates/snappy-transfer` — Async file transfer queue with pause/resume, throttling, conflict resolution, and BLAKE3 verification.
- `crates/snappy-network` — Instant HKCU WSL distro discovery, SMB/UNC bookmarks, and WSL/POSIX/relative path converters.
- `crates/snappy-fs` — Fast Win32 directory scanner, drive/known-folder discovery, per-tab background worker, and live folder watcher.
- `crates/snappy-index` — Power search query parser, cancellable recursive search & Flat View, streaming inline folder sizes, and opt-in NTFS USN fast path.
- `crates/snappy-shell` — Windows Clipboard (`CF_HDROP`), classic `IContextMenu`, HKCU default file manager handler, Recycle Bin, Terminal, RAM telemetry, and native WinHTTP auto-updater.
- `crates/snappy-preview` — Independent multi-format preview engine (pure-Rust visual PDF, images, in-archive previews, Office XML/RTF/CSV/EPUB/Media, syntax highlighting, thumbnails).
- `crates/snappy-tools` — Built-in pro utilities (Batch Renamer, BLAKE3 Duplicates, Disk Treemap, Folder Sync, Hashes, Color Labels, Git badges, Media converter, Folder Rules).
- `crates/snappy-ui` — Native Win32 + Direct2D/DirectWrite renderer, Details/Grid/Miller views, Dual-Pane, Transfer Queue overlay, Command Palette, and Pro Tool modals.
- `crates/snappy-app` — Thin executable entry point (`snappy-explorer.exe`) with dynamic icon/manifest/version resource embedding.

## Build & Run
```powershell
cargo test --workspace
cargo build --release
.\target\release\snappy-explorer.exe
```

## Release Packaging
```powershell
.\scripts\build-release.ps1
```
Produces `dist\SnappyExplorer-1.0.0-x64.msi`, `dist\SnappyExplorer-1.0.0-x64-portable.zip`, and `dist\SHA256SUMS.txt`.
WinGet manifests live under `packaging\winget\`.
