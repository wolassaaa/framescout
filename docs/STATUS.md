# FrameScout v2 Status

Plan: [docs/plans/2026-11-rebuild-plan.md](plans/2026-11-rebuild-plan.md). v1 is preserved under the git tag `legacy-v1`.

## Step 1 — skeleton, import, fast browsing (2026-11-17)

Delivered:

- Tauri 2 desktop app with a `framescout-core` library and a React interface (sidebar of shoots, virtualised grid, loupe with filmstrip, EXIF inspector).
- Folder import by picker or drag-and-drop; JPEG paired with RAW by name for all major makers; RAW-only files counted and reported, not imported.
- SQLite library and derived-image cache in the app's local data folder. Thumbnails (512 px) and previews (2560 px) come from one read of each source, using JPEG DCT scaling, in capture order; the loupe requests its own preview and prefetches the next three.
- Keyboard: arrows/Page/Home/End, `G` grid, `E`/Enter loupe, `Z` 100 % zoom, `Esc` back.

Measured on a real Canon EOS R5 Mark II folder (8,000 JPG, 6,571 paired CR3, ~20 MB per JPEG, 16 threads, read-only):

| Measure | Result | Target |
| --- | --- | --- |
| Scan, pair and read EXIF for 8,000 photos | 0.19 s | — |
| First preview, cold | 0.60 s | ≤ 3 s |
| Thumbnail + preview per photo (parallel, cold) | 75 ms wall | — |
| Raw sequential read of the same disk | ≈ 42 ms per JPEG | (disk floor) |
| Source files changed | none | none |

Tests: `framescout-core` 12 Rust tests (pairing, EXIF parsing, sizes, orientation, corrupt input, source bytes unchanged, re-import, reopen); 6 Vitest tests (navigation, grid windowing, formatting). Clippy and rustfmt clean; `npm audit` clean.

Not yet verified: the ≤ 50 ms frame-to-frame target and the window itself were not driven by an automated test. The UI has been compiled and launched but not checked on screen by the agent.

Next: step 2 — keep/reject/stars/colour labels with undo, metadata filters, burst grouping and compare.
