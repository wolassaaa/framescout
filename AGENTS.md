# FrameScout delivery rules (v2)

FrameScout v2 is a Windows desktop culling tool for RAW+JPEG shooters: import a card or folder, browse the camera JPEGs fast, cull, group, tag, then hand the result to Lightroom. The active plan is `docs/plans/2026-11-rebuild-plan.md`; build its steps in order and record each one in `docs/STATUS.md`.

The v1 code is preserved under the git tag `legacy-v1`. `reference/` keeps its focus/exposure algorithms (`reference/ai-worker`, with tests) and strategy files as a test oracle when porting; it is not shipped. `docs/legacy/` holds the v1 specification for background only.

## Layout

- `crates/core`: all logic (scanning, RAW pairing, EXIF, derived images, SQLite library, finishing: Recycle Bin and XMP sidecars). Must be testable without Tauri.
- `src-tauri`: thin Tauri 2 commands and background jobs over `framescout-core`.
- `src`: React + TypeScript interface. Interface copy lives in `src/strings.ts` (Chinese first).

## Non-negotiables

- Source files are read-only during import, browsing, analysis and tagging. Nothing is written next to a photo except XMP sidecars after explicit confirmation.
- Never permanently delete. Removing rejects means moving the JPEG, its RAW and its sidecar, only after the user confirms a batch, to the holding folder `确定删除` at the root of the same volume (or to the Windows Recycle Bin when the user picks it). The move must be undoable. FrameScout never deletes anything inside the holding folder; the user empties it. Never delete or modify files on a memory card.
- Display and analysis use the camera JPEG. RAW files are paired by name only; do not decode RAW. (Extracting a RAW's embedded preview for RAW-only shoots is a later, separately planned step.)
- Local-first. Cloud analysis is opt-in, clearly labelled, sends only downscaled JPEG proxies within a budget, and never sends faces, RAW, paths or EXIF. API keys go to Windows Credential Manager.
- AI only proposes. Every suggestion shows its reason and can be reversed in one action; a human decision always wins.
- Keyboard-first and instant: browsing must not wait on background work.
- Models must have a recorded, redistribution-compatible licence before they are bundled.

## Checks before reporting a step done

`npm run check` (TypeScript, Vitest, `cargo test --workspace`), `cargo clippy --workspace --all-targets` with no warnings, `cargo fmt --all -- --check`, and the step's acceptance criteria from the plan. Speed claims are measured with `cargo run --release -p framescout-core --example bench_import -- <folder>` (import and previews), `cargo run --release -p framescout-core --example bench_card_copy -- <card root> <destination> [photos]` (card import: copy speed, hashes, card unchanged), `npm run measure:flips` (frame-to-frame time in the loupe; needs `.demo/`) and `cargo run --release -p framescout-core --example sharpness_scan -- <folder> <output> [photos]` (quick-pass timing, score spread and frames to check the thresholds by eye). CI (`.github/workflows/ci.yml`) runs the same checks on Windows and builds the installer.
