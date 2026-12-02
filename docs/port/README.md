# Rules for working on the GPUI port

- Read `docs/PARITY.md` (decisions + status) first, then the notes for your area: `backend.md`, `ui.md`, `gpui-guide.md`.
- The Tauri sources (`src-tauri/`, `ui/`) are the reference. Port behaviour exactly; read the real code, not just the notes.
- noxx-switcher (a finished GPUI port by the same author) is at `/home/cero/Projects/noxx-switcher`. Copy its patterns (theme, motion, assets, widgets, overlays) instead of inventing new ones.
- Never add `gpui`/`gpui-pre` directly; use `gpui-kit`. Windows-only code goes behind `cfg(windows)` with a Linux no-op.
- Before every commit both must pass:
  - `cargo check --workspace --all-targets`
  - `cargo check --workspace --target x86_64-pc-windows-gnu`
  - plus `cargo test -p <crate>` for the crate you touched.
- Commit small and often, with plain messages in the repo's style (a sentence saying what changed). Update the rows you finished in `docs/PARITY.md` in the same commit.
- Do not edit `src-tauri/` or `ui/`.
- Dev data folder: set `NOXX_DATA_DIR` to a scratch folder so you never touch the real `%APPDATA%`/`~/.local/share` data.
