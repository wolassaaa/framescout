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

## Interface redesign — "darkroom contact sheet" (2026-11-17)

Replaced the generic three-column layout (and anything resembling v1's "Midnight Pit Wall" dashboard) with:

- A library home of shoot cards with cover frames, serif titles and capture spans; camera folders such as `100EOSR5` are named with their parent (`3.13 · 100EOSR5`).
- A contact-sheet grid of 3:2 frames with edge-print captions (frame number, capture time, RAW type) and a grease-pencil mark on the current frame.
- A full-bleed loupe with viewfinder-style corner readouts and a filmstrip; photo details moved into a sheet toggled with `I`.
- Warm carbon chrome with grain only outside the photos; Fraunces, Hanken Grotesk and Martian Mono bundled locally (no network fonts).

For interface work without the desktop shell, `export_demo` builds a sample from real folders into the git-ignored `.demo/`, which only the Vite dev server serves (`npm run dev`). Checked in the browser at 1440×900 and the pane's own size on 480 sampled R5 frames. Checks: 13 Rust tests, 7 Vitest tests, clippy, rustfmt, production build (no demo files in `dist`).
