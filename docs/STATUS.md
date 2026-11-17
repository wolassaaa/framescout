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

## Step 2 — culling: marks, undo, filters, bursts, compare (2026-11-17)

Delivered:

- Keep / reject / unflag (`P` / `X` / `U`), stars (`1`–`5`, `0` clears) and colour labels (`6`–`9` red, yellow, green, blue; same key again removes). Marks apply to the multi-selection when there is one (Ctrl/Shift-click, `Ctrl+A`), otherwise to the current frame. After keep or reject the cursor moves on (toggle in the filter bar).
- Undo and redo (`Ctrl+Z`, `Ctrl+Shift+Z` / `Ctrl+Y`), 300 steps; a batch undoes as one step. Marks show at once and are stored in the background; a failed store puts the old marks back.
- Marks are stored in SQLite (migration 2) against the photo id. Re-import now updates file facts in place and drops only photos that left the folder, so decisions survive re-import and restarts.
- Filter bar: all / unflagged / kept / rejected with counts, minimum stars, colour, camera, lens, shutter bucket (≤1/1000, 1/1000–1/250, >1/250 for panning), ISO bucket. The cursor stays on the same photo when filters change.
- Bursts: consecutive frames from one camera less than 1 s apart form a burst, computed on load from capture time. `S` stacks each burst behind its best frame (kept, then highest rated, then first not rejected).
- Compare (`C`): the current burst, or 2+ selected frames, four at a time in whichever layout makes them largest; arrows move the pencil, marks apply to the focused frame, `Enter` opens it in the loupe, `Esc` returns.
- Contact-sheet marks: a grease-pencil stroke across rejects, a green tick on keeps, stars and colour in the edge print, a pile look for stacks.

Acceptance:

| Check | Result |
| --- | --- |
| 100 keyboard decisions then 10 undos (browser demo, 160 R5 frames) | 25 kept / 25 rejected → 23 / 23, exactly the last 10 decisions undone |
| Same sequence as a Vitest test | passes |
| Decisions survive restart | Rust test: marks survive reopen and re-import, removed files drop out; demo: survives reload |
| Invalid marks (flag, stars, colour, unknown photo) | rejected as a whole batch, nothing written |

On the sampled R5 folders, bursts come out as held-shutter runs (e.g. 15, 80 and 65 frames at 30 fps), split by pauses of several seconds.

Checks: 17 Rust tests, 15 Vitest tests, clippy, rustfmt, production build.

Not yet verified: the desktop window itself (the `apply_marks` command compiles and is covered through the core tests, but the agent did not drive the Tauri window).

Next: step 3 — move rejects (JPEG + RAW + sidecar) to the Recycle Bin after confirmation, with undo; write XMP that merges with existing sidecars.
