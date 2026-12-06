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

## Step 3 — finishing: Recycle Bin and XMP (2026-11-22)

Delivered:

- A finishing page (`F`, or 收尾 in the top bar). It shows kept / rejected (with the total size of the files that would move) / unflagged, a switch for each of the two actions, and the choice of colour-label language. Nothing moves and nothing is written until the user confirms (the button, or `Ctrl+Enter`; a bare `Enter` does nothing). Afterwards it shows what happened and offers undo.
- Recycle Bin. A rejected photo moves as a whole: the JPEG, its RAW and its sidecars (`IMG_1.xmp`, and `IMG_1.CR3.xmp` / `IMG_1.JPG.xmp` if present). `IMG_1.xmp` stays when another file in the folder shares the name. If one file of a photo will not move, the files of that photo that already moved are brought back, so a photo is never split between its folder and the bin; the photos the run had not reached get another pass.
- No permanent deletion. Asked to run without dialogs, Windows deletes for good whatever it cannot recycle and reports success, so there are two checks. Before the shell is called: only a fixed volume with a working bin is accepted (removable, network, optical, RAM disk and unknown volumes are refused, as is a volume whose bin is switched off, or a file larger than the bin). Inside the shell operation: a callback fails any item Windows is not going to recycle, which stops the batch. A photo under `DCIM` at the root of its volume counts as being on a card, which refuses both recycling and sidecars. `crates/core` has no call that deletes a file outside its tests.
- Undo. Every run is recorded in the library (migration 3), so undo also works after a restart. Files return from the bin to where they were; a file whose place has been taken stays in the bin (checked before the shell call and again inside it). A merged sidecar gets its previous bytes back from a copy kept in the app's data folder; a sidecar FrameScout created goes to the Recycle Bin; a sidecar another program has changed since is left alone. Recycled photos keep their rows and decisions, hidden, through re-import.
- XMP. `xmp:Rating` (1–5), `xmp:Label`, and for kept photos `xmpDM:pick="1"` with `xmpDM:good="true"`. A new sidecar is `<raw name>.xmp` next to the RAW. An existing sidecar is merged by changing only the bytes of those values (or adding them as attributes); the result is read back and the merge is refused if any other element, attribute, text, comment or processing instruction differs. A mark that is not set in FrameScout does not clear a value the sidecar already has. A sidecar that is not UTF-8, not XML, or shaped unusually is left untouched and listed. Nothing but `.xmp` files is ever written next to photos, not even temporary files.

What Lightroom Classic does, looked up before deciding (community experts and Adobe help; nothing was tried in Lightroom here):

- It reads `.xmp` sidecars only for proprietary RAW. For a JPEG it reads only metadata inside the file, so a photo with a JPEG and no RAW cannot be reached by a sidecar. FrameScout writes nothing for those photos and says how many there are. **Open decision for the user:** leave it so, or add an opt-in that writes into the JPEG itself, which the project rules currently forbid.
- With Lightroom's default preference the JPEG of a RAW+JPEG pair is not imported separately and the RAW picks up `IMG_1.xmp`. With "Treat JPEG files next to raw files as separate photos" on, the JPEG gets nothing.
- `xmp:Label` is matched as text against the names in the active colour label set, so the label language is a choice on the finishing page (红色… or Red…). The Chinese names come from a single source.
- Pick flags are read from XMP since Lightroom Classic 13.2. No source confirms this for a sidecar written by another program.
- Photos already in a catalog need Metadata → Read Metadata from File; importing must go through the Files section, not Devices.

Acceptance:

| Check | Result |
| --- | --- |
| JPEG, RAW and sidecar move together | Rust tests, with a stand-in bin and with the real Recycle Bin |
| Undo restores | Real Recycle Bin: every file back with identical bytes; a taken place is not overwritten |
| A volume without a bin is refused | Policy tests for every volume kind; a finishing run on such a volume moves nothing, bytes identical. On this machine, through `\\localhost\C$`: refused by the volume check, and with that check bypassed, refused by the shell callback; the files stayed |
| Source bytes of kept photos unchanged | Rust test, stand-in and real bin |
| Existing XMP merged, unknown fields and keywords kept | Byte-level tests: the merged file differs from the original only in the values set |
| Lightroom reads stars and labels | **Not verified.** Needs Lightroom Classic; see the checklist |
| Restoring by hand from the Recycle Bin window | **Not verified** by the agent; see the checklist |

Measured against the real bin (300 files of 64 KB, drive C:): 10.6 ms per file into the bin, 17.4 ms per file back. A thousand rejected RAW+JPEG pairs is about 21 s; the page shows no progress while it runs.

Checks: 38 Rust tests (17 before this step) plus one timing test run by hand, 21 Vitest tests (15 before), clippy, rustfmt, production build. The finishing page was walked through in the browser demo on synthetic frames: plan, confirm, result, undo. The demo touches no files.

Not verified, and known limits:

- Everything on the Lightroom side, and the desktop window itself: the agent did not drive either.
- A volume set to "remove files immediately" and a file larger than the bin. Both are refused by the check before the shell call (read from Explorer's settings in the registry). Whether the shell callback also catches them is not confirmed by any source, and trying it means changing a system setting.
- Returning a file from the bin leaves the bin's own small record of it (a `$I` file of about 160 bytes) behind. The Recycle Bin window does not list such records and emptying the bin clears them. The tests on this machine left about 330.
- Paths longer than 260 characters and `subst` drives were not tried. The expected failure is that the file stays and is listed.
- Copies of merged sidecars stay in the app's data folder (`undo/`) after an undo.
- The roadmap's other week-1 items were outside this step. Frame-to-frame time is in the next section; checking steps 1–2 in the desktop window is still open.

Checklist for the user (needs the desktop app and Lightroom Classic; use a copy of a shoot on a local disk):

1. `npm run app`, import the copy, reject some frames, keep some, give stars and colours. Include a pair that already has a `.xmp` from Lightroom with Develop edits and keywords, and a JPEG without RAW.
2. Press `F`. The page should show kept / rejected with the size in GB / unflagged, and the count of JPEG-only photos. Confirm.
3. In the folder: rejected JPEG, RAW and `.xmp` are gone together; the kept RAW files have a `.xmp`; no JPEG or RAW of a kept photo changed (size and modified time).
4. In the Recycle Bin window the rejected files are listed; restore one by hand from there and check it returns.
5. Reopen the page and undo the run: the rest return, new `.xmp` files leave, the edited one reads as before.
6. Run the finish again, then in Lightroom Classic import the folder through the Files section: stars, colour labels and pick flags should show. If labels show white, switch the label language on the finishing page and repeat. For the pair that had a sidecar, its Develop edits and keywords should still be there.
7. Point FrameScout at a folder on a USB stick, a card or a network drive: the page should refuse to recycle and say why, and nothing may change there.
8. Optional: set one drive's Recycle Bin to "Don't move files to the Recycle Bin" and try a test folder there: it should be refused.

## Step 3 reviewed: one way to lose photos and five other faults fixed (2026-11-29)

The step 3 code was reviewed by a second agent that had not written it. It found one path that could delete photos for good and five faults that could leave a run in a wrong or stuck state. All six are fixed, each with a test that failed before the fix.

| Found | What could happen | Now |
| --- | --- | --- |
| A run larger than the room left in the Recycle Bin was not checked. Only each single file was compared with the bin's size. | A full bin makes room by deleting its oldest items for good. In a large run those are the first rejects of the run itself, and anything already in the bin. On this machine the bins hold 97 GB (G:), 32 GB (D:) and 20 GB (C:); a few thousand rejected RAW+JPEG pairs are more than that. | The rejects of a run are added up per volume and compared with the bin's size minus what it already holds. If they do not fit, the whole run is refused before anything moves (`bin-full`), on the finishing page, again when the run starts, and again inside the Recycle Bin module. The size is the one set in the bin's properties, or Windows' default for a volume that has none (a tenth of the first 40 GB plus a twentieth of the rest, which matches all three volumes here). |
| A run went on record only after the shell had finished all of it. | The window closed or the app crashed during a long run: the files were in the bin with nothing on record, no undo was offered, and a re-import dropped the photos' decisions. | The shell gets the run in parts of 64 photos, and each part is on record before the next starts. |
| Undo took "cannot be reached now" for "gone". | Undo with the shoot's drive unplugged reported every file as gone from the bin and closed the run. After plugging the drive back in, the files were still in its bin but FrameScout could no longer return them. A sidecar that could not be read was skipped without a word. | Files and sidecars on a drive that is not connected, and sidecars that cannot be read, stay on record and are listed; undo can be run again. |
| An existing sidecar is overwritten in place (nothing else may be written next to a photo), and undo did not recognise one cut off in the middle. | A crash or power cut during the write left half a sidecar. Undo took it for a file another program had changed and left it. | A note in the app's data folder exists exactly while a sidecar is being overwritten. Undo that finds the note restores the sidecar from the copy made before the write. If a failed write cannot put the old bytes back, the sidecar stays on record as damaged instead of being reported as untouched. |
| A photo's RAW was taken from what the import had stored. | RAW files copied into the folder after the import (a second card): a reject lost its JPEG while its RAW stayed, and a kept photo was counted as JPEG-only and got no sidecar. The same for a second RAW of the same name (a DNG next to a CR3). | A photo is paired with every RAW of its name that is in the folder when the page opens and when the run starts. |
| The run tried again after every file that would not move. | With every delete blocked (a security tool, read-only permissions), each photo cost its own pass over all the remaining ones, with the page frozen. | After three passes in a row that moved nothing, the rest is left alone and counted as not processed. |

Not verified, and known limits:

- The Recycle Bin was not filled to watch Windows discard items. The refusal does not depend on seeing it: a run that fits never gets there.
- A crash while the shell is busy with one part still leaves that part off the record: up to 64 photos, whose files are in the bin and can be restored from the Recycle Bin window. Closing that gap means finding a file in the bin by where it came from, which is not built.
- Two of the new branches have no test that failed first, because they need a failure that cannot be staged from a test: the old bytes of a sidecar not going back after a failed write, and the library refusing to record a part of a run (that part is then brought straight back from the bin).
- A finishing run that does not fit is all or nothing. There is no finishing in several smaller runs; the way through is to raise the bin's size for that drive (Recycle Bin, Properties, Custom size) or to empty the bin first.
- Left open from the review, none of them losing data: a photo whose files could not all be brought back after a failed move is reported as left whole; a different file that takes a recycled photo's name shows as rejected; a sidecar another program writes between FrameScout reading and writing it is overwritten (the copy holds the older bytes); a failed reload after a successful run shows an error until the page is reopened; FrameScout cannot clear a star, label or pick it wrote earlier; a DNG gets a sidecar that Lightroom may not read; the test of the shell's own check is skipped without notice where `\\localhost\C$` is not available, and the `IMG_1.CR3.xmp` name forms have no test.

Checks: 49 Rust tests (38 before the review), clippy, rustfmt. One more step for the checklist above:

9. Set the Recycle Bin of a test drive to a small custom size (say 100 MB), reject more than that in a copy of a shoot there, and press `F`: the page should refuse to recycle and say the bin has no room. Nothing may move. Set the size back afterwards.

## Frame-to-frame time: measured and brought inside the target (2026-11-29)

Roadmap week 1 asked for an automated measurement of KPI S3 (95% of flips within 50 ms), which steps 1 and 2 had left unverified. Measuring it showed the target was missed, so the loupe was changed and measured again.

Delivered:

- Flip timing inside the app. A key that moves to another frame in the loupe (arrows, Page, Home, End, or the step forward after `P` / `X`) starts a timer; it stops when the browser reports that frame's preview as drawn (Element Timing, which WebView2 has). The small stand-in shown while a preview is still being made does not stop it, since a photo cannot be judged from that; such a flip is counted as one that showed the stand-in first, and its time runs until the preview. A frame the photographer passed before its preview appeared is counted as overtaken and has no time. The times are a histogram of whole milliseconds, rounded up, kept in the webview's local storage, so they add up over a real cull and survive a restart. Recording never causes a render.
- The reading is at the foot of the info sheet (`I`): the time 95% of flips were within, the median, the slowest, the share within 50 ms, how many flips showed the small stand-in first, how many were overtaken, and a reset.
- `npm run measure:flips`: the same reading without a window. It serves the interface with the `.demo/` sample, opens it in headless Edge, presses real keys through the DevTools protocol and reads the app's own log. It exits with an error when the one-flip-every-250-ms run misses the target or any of its flips did not end at a preview.
- The fix. Previews of the next frames were fetched ahead but not kept: the browser dropped them, and each flip read and decoded its 2560 px preview again (about 26 ms until loaded, 19 ms more until decoded). The loupe now holds the frames around the cursor decoded (the current one, three ahead, one behind, and the last few it left). It also holds previews whose path came from the background cache job, which the old code never fetched ahead at all.

Measured with `npm run measure:flips` on this machine: headless Edge 158 drawing through the RTX 5080 (Direct3D 11), 1920 × 1080, 150 flips per run, previews made from 8,192 × 5,464 R5 Mark II JPEGs.

| One flip every 250 ms | Median | 95% within | Slowest | Within 50 ms |
| --- | --- | --- | --- | --- |
| Before (one run of 120 flips) | 50 ms | 77 ms | — | about half |
| After (four runs) | 19–24 ms | 24–39 ms | 33–49 ms | 100% |

With the arrow key held down (a key every 33 ms), after the change: 140 to 150 of 150 frames were drawn, 95% of them within 24–56 ms, and 0 to 10 were overtaken. Before the change this was not measured in a way that can be compared.

Checks: 49 Rust tests, 49 Vitest tests (21 before: 22 for the timing, 6 for holding frames), clippy, rustfmt, production build. The info sheet was looked at in the browser demo; the pane was in the background there, which slows its drawing, so no times were taken from it.

Not verified, and known limits:

- The desktop window. Headless Edge is the same engine as WebView2, but the window loads previews through Tauri's asset protocol and was not driven. The app's own reading is how to check it: flip through a shoot in the loupe, then press `I`.
- Previews that do not exist yet. The demo's previews are all made, as they are in the app once the cache for a shoot is full. A flip to a frame whose preview is still being made waits for it and will be slow; how often that happens during a real import is not measured.
- Other machines. One desktop with a fast graphics card; no laptop or integrated graphics.
- Windows may hold back the exact draw time of an image loaded through the asset protocol. The app then uses the moment the report arrives, which is later, so the reading can only be too slow, not too fast.
- Clicking a frame in the filmstrip is not timed; only keys are.
- Checking steps 1 and 2 in the desktop window, the other half of this roadmap item, is still open. It needs the window; see the checklist below.

Checklist for the user (the desktop app; about ten minutes):

1. `npm run app`, open a shoot whose progress bar has finished, press `E`, and walk through 200 frames with the arrow key at the pace of a real cull. Press `I`: the first line under 翻图响应 should be green and read 50 ms or less.
2. Reset it (清零), hold the arrow key down for a few seconds, and read it again.
3. While there, confirm steps 1 and 2 on screen: import by picker and by drag-and-drop, `P` / `X` / `U`, stars, colours, `Ctrl+Z`, the filter bar, `S` to stack bursts, `C` to compare.

Next: step 4 — card detection, copy with verification, browse while copying.

## Step 4 — card import: detection, verified copy, culling while it copies (2026-11-30)

Built in roadmap week 2 at the user's request, before the step 3 checklist above was done in the desktop window. Steps 3 and 4 both still wait for that check.

Delivered:

- Card detection. Every two seconds the app looks at each drive's root (removable drives, and fixed drives other than the system drive, for CFexpress readers that Windows reports as fixed) for a `DCIM` folder. A card that appears opens the import page; the library page lists the cards plugged in and offers 从存储卡导入, which takes any folder on a card (the root, `DCIM` or a camera folder) for readers that are not noticed. Windows sends no device event to a program without its own window procedure, hence the polling; it reads only the drive roots.
- The import page shows the card's photos and size, the RAW files without a JPEG (copied, not shown) and the other files (videos, the camera's own files; not copied), and asks for the photo root (remembered), date (of the card's first photo) and a name. The photos go to `<photo root>\YYYY\YYYY-MM-DD name\`. Before anything is written it lists what is already there and what is in the way.
- The copy. Card files are only opened for reading. Each photo's files go RAW first, JPEG last, each one under a temporary name (`*.framescout-part`), read back from the disk past Windows' file cache and compared by BLAKE3 hash with the bytes read from the card, and only then renamed to its real name, with a rename that fails rather than replace a file. The card's file times are kept on the copies. Every file goes into a manifest with its hash, in the app's data folder (`imports\*.tsv`).
- What is never done: a file at the destination is never replaced. A file of the same name and size is compared by hash and skipped when equal (so a second import of the same card is a check, not a copy); anything else of the photo's name (another day's `IMG_0001.JPG`, another camera's RAW) keeps the whole photo out, before any of its files is written, so a RAW never lands next to a JPEG that is not its own. Card folders such as `100CANON` are kept only when two of them hold the same name. A destination on the card itself is refused.
- Culling while it copies. Each photo goes into the library about a second after it lands, with its thumbnail and preview made alongside the copy; the shoot opens by itself on the first photo if the library page was showing, and marks made during the copy stay. A thin bar at the top shows the copy and can stop it. Taking the card out, or losing the destination drive, stops the copy between files and says so. A full scan at the end settles the shoot.
- The result panel: photos copied and checked, files skipped because they were already there, anything left out and why, and the manifest's path.

Measured with `cargo run --release -p framescout-core --example bench_card_copy -- <card> <destination> 100`: the first 100 photos of the R5 Mark II folder (124 files, 4.6 GB; its parent reached through a junction named `DCIM`, since no card was at hand), from the G: hard disk to the D: SSD.

| Measure | Result |
| --- | --- |
| Describe the card (8,000 photos, 14,607 photo files) | 0.6–3.3 s |
| Copy, write and read back from the disk | 330 MB/s with the source cold (13.9 s); 371 MB/s on a second run, from the OS cache |
| First photo in the library | 0.23–0.25 s after the start |
| Copies and card files hashed again against the manifest | 124 of 124 equal |
| The source folder's 14,716 files (size and time) | unchanged |

A second agent reviewed the step and found nothing that writes to the card or replaces a file. It found three faults, all fixed with tests: a RAW could be paired with another photo's JPEG after the camera's counter rolled over (pairing goes by name without extension, the folder rule went by full name); the read-back was answered from Windows' file cache, so it did not prove the disk held the bytes; and a panic in the copy, or reloading the window during it, left the copy bar up and every later import refused.

Checks: 65 Rust tests (49 before; 16 for the import), 53 Vitest tests (4 for the import), clippy with warnings as errors, rustfmt, production build.

Not verified, and known limits:

- A real card and reader. The copy was measured from a hard disk; card speeds, readers that Windows reports in other ways, and the page opening on insertion were not tried. The test of the drive scan only runs where a card is plugged in.
- The card is read once. The check proves the copy on the disk holds the bytes the reader returned; a reader that returns wrong bytes without an error is not caught. A second read of the card would catch it at twice the card time.
- Closing the app during a copy: there is no question first. Photos that landed in the last second are not in the library until the folder is imported again, a `*.framescout-part` file stays until the same import runs again, and the RAW-only count is not refreshed.
- Flips during a copy: the open shoot's list is fetched again about once a second while photos arrive; flip times during a copy were not measured.
- Videos are not copied.

Checklist for the user (about fifteen minutes, needs a card):

1. `npm run app`, then put a card in. The import page should open within a few seconds. If it does not, use 从存储卡导入 on the library page and pick the card, and note the reader's make.
2. Pick a photo root, a name, and start. The shoot should open while the bar runs; cull a few frames during the copy, and stop and restart it once.
3. When it ends, check on the card that nothing changed (same file count; Explorer's modified times), and that the shoot holds every photo with its RAW.
4. Put the same card in again and import to the same name: everything should be reported as already there, nothing copied.
5. Pull the card during a copy: the bar should stop and say the card was removed; import again to finish.

## Installer and automated checks (2026-11-30)

- `.github/workflows/ci.yml`: on every push and pull request, on Windows, `npm run check`, clippy with warnings as errors, rustfmt and the production build; then the NSIS installer, kept as a build artifact. A tag such as `v2.0.0-beta.1` also attaches the installer to a draft release, published by hand. Not run yet: it runs once this is pushed.
- The installer: `npx tauri build` makes `target\release\bundle\nsis\FrameScout_0.2.0_x64-setup.exe` (3.9 MB). It installs for the current user without administrator rights, in Chinese or English, and shows the MIT licence. It is not code-signed, so Windows SmartScreen warns before it runs.
- `scripts\sandbox-install.ps1` opens the newest installer in Windows Sandbox, a clean Windows that is discarded on close; that is the M2 check "installs and runs on a clean Windows". Windows Sandbox is not turned on on this machine (Settings, Optional features, More Windows features, Windows Sandbox; needs a restart), so the check has not been done.

Next: the step 3 and 4 checklists in the desktop window; then step 5 (focus and exposure, YOLOX).

## Step 5, first part — the quick sharpness pass (2026-12-05)

Built at the user's request before the subject detector: the GPU is not set up yet, and a pass on pixel maths gets through a whole shoot quickly, where YOLO goes frame by frame. EXIF stays what it was in step 2 (filters by camera, lens, shutter, ISO); the shutter speed is used here only to protect panning shots.

Delivered:

- Measures (`crates/core/src/analyze/quality.rs`). Laplacian variance (4-neighbour) on a 1600-pixel proxy, ported from v1's `quality.py` and checked against it (same values on a test pattern, whole frame and crop, from v1's Python). The quick pass takes the variance of the sharpest of about 200-pixel tiles (`peak`), so a sharp car on a blurred background counts as sharp, plus the whole frame's (`whole`) and the share of crushed shadows (≤5) and blown highlights (≥250). One pass over the pixels.
- When. The cache job measures each photo while it makes its thumbnail and preview, from the same read of the source (`Library::prepare`): the preview-sized image is fitted to 1600 pixels and measured on the way down. A photo whose cache already exists is measured from its preview. Measures go into a new `measures` table (migration 4) keyed by the photo's cache key and `MEASURE_VERSION`, so each photo is measured once; suggestions are worked out from the stored measures each time photos load, so thresholds can change without measuring again. The window gets a `scored` event per photo; browsing never waits on it.
- Suggestions (`analyze/policy.rs`, motorsport preset). Sharpest tile under 20: suggest rejecting (out of focus or shaken: nothing in the frame is sharp). Under 60: ask for a look. Slower than 1/250 s (possible panning): never suggested for rejection; under 20 only a look, 20–60 kept. Clipped shadows or highlights: a look, never a rejection on their own. Every suggestion carries its reasons.
- Interface. A word on the frame's lower corner: 失焦 (suggested rejection), 存疑 (look), 最清晰 (the sharpest frame of its burst). A filter (hide suggested rejections, only questioned frames, only suggested rejections, with counts) and an order (time, softest first, sharpest first). A stacked burst is covered by its sharpest frame unless the person has kept, rated or rejected one. The inspector (`I`) shows the verdict, the two figures, the share of the burst's sharpest and the reasons in words. A frame kept by hand is never flagged or counted as questioned: the person has decided. Nothing is marked automatically; to act on the suggestions, filter, `Ctrl+A`, `X`, and `Ctrl+Z` takes it back.
- `cargo run --release -p framescout-core --example sharpness_scan -- <folder> <output> [photos]` measures a folder (read only) and writes `scores.csv` and small copies of the frames at the low end, around each threshold and at the top, to check the thresholds by eye.

Calibration, on the 480 demo previews from the R5 Mark II F1 shoot (3.13, 2560 pixels; the source drive was not connected): 23 ms per photo on all cores including decoding; sharpest-tile values p5 123, median 543, p95 1514. With 60/20: 476 kept, 4 to look at, none rejected. By eye: the four lowest (12–24) are focused on the fence, the car fully blurred; a sharp-haired spectator with a blurred car scored 21, which is why the rejection line stays at 20; at 1/160 a failed pan scored 40 and a good one 78. In the demo with bursts stacked, every cover changed to the frame the pass found sharpest.

Checks: 78 Rust tests (65 before; 13 for this step: the v1 oracle, tiles, policy, storage and measuring once, measuring on the way down matching measuring the preview), 59 Vitest tests (6 for this step), clippy with warnings as errors, rustfmt. The interface was checked in the browser demo with the scores merged in from `sharpness_scan`.

Not verified, and known limits:

- The desktop window: the `scored` events and the stored measures were not seen in the app itself, only in tests and the demo.
- Import speed with measuring: `bench_import` was not run again (the photo drive was not connected). Measuring adds a fit to 1600 pixels and one pass over it per photo on top of the preview.
- Thresholds come from one shoot. The misses a sharpest-tile measure cannot see: a sharp background with the subject blurred (focus on the fence behind a sharp car would pass), and grain or busy texture scored as detail at high ISO. Both need the subject detector, which is the next part of step 5 (built behind the `detector` feature, off by default, not wired in).
- S2 and Q1 (wrong rejections, recall of technical failures) need the person's own decisions on shoots A and B.

Next: re-tune on the 800 GB library when it is connected and on shoots A and B; the evaluation tool; the detector once the GPU is set up.

## Step 5, research — what pixel maths can tell, on the card and faster (2026-12-06)

Overnight work on the 800 GB library (`G:\f1`, R5 Mark II, three F1 days, read only) at the user's request: how far plain arithmetic on the pixels goes in judging what kind of photo a frame is and how good it is, with no vision model; shooting-style modes; the measures on the graphics card (RTX 5080); and speed. Nothing here is wired into the app yet except the faster resize. Experimental code is behind no feature unless noted and is not used by the interface.

Delivered:

- Profile (`analyze/profile.rs`). One pass over the 1600-pixel proxy gives: luminance percentiles, mean and log-average key; tone class (under-exposed, low key, normal, high key, over-exposed, flat); RMS contrast; noise (Immerkær, on the flatter half); colourfulness (Hasler–Süsstrunk), saturation and midtone colour cast; streaking of the soft half and of the sharpest tile (structure-tensor coherence) and its angle; `crisp`, the sharpness in the weakest direction at the best tile (Shi–Tomasi); where the sharpest tile is and how much of the frame is nearly as sharp; horizon tilt; a 64-bit difference hash. 34 ms per photo on one core.
- Exposure against the shoot and a style (`analyze/exposure.rs`). Each frame's key is compared with the shoot's median key in stops, and a style (standard, low key, high key) sets how dark or bright a frame may be and how much may clip before it is noted. Low key accepts 2.5 stops under the shoot and no highlights above 0.35; high key the mirror. Notes only; not yet stored or shown.
- Graphics card (`analyze/gpu.rs`, `gpu.wgsl`, feature `gpu`, off by default). A wgpu compute shader computes the sharpness tiles, the structure tensor and the luminance histogram, one workgroup per tile with the CPU's tile edges: the figures match the CPU's exactly (0.00 % difference on 50 photos). 3 ms per photo including upload and read-back, against 7.3 ms on all 16 CPU threads.
- Speed. The preview and proxy resizes now use `fast_image_resize` (SIMD; bilinear convolution widened to the scale, as before): 387 → 27 ms per photo on one core. Sharpness figures move by at most 3.5 % (1.2 % on most). JPEGs are now decoded by Windows' own decoder (Windows Imaging Component, `src/wic.rs`), which shrinks while decoding; anything it does not return as plain 8-bit colour, or fails on, goes to `jpeg-decoder` as before. The file is read into memory first, so WIC never opens the source. Against `jpeg-decoder` on 30 photos: 307 → 250 ms on one core, pixels 0.2 levels apart on average, sharpness figures within 4.2 % (about 3 % lower across a shoot). `derive::SYSTEM_DECODER` switches it off; `FRAMESCOUT_JPEG=jpeg-decoder` does so for `bench_import`. The profile was made 1.5 times faster (no logarithm or square root per pixel, integer colour sums, the noise median from a sample, the hash from cell means).
- Pans that did not hold the car (in the app). The quick pass now also measures `crisp` (`Frame::crisp`, the same figure as the profile's and the card's), stored with the measures (migration 5, `MEASURE_VERSION` 2, so every photo is measured once more, from its preview when there is one). A frame slower than 1/250 s whose `crisp` is under 400 gets "look" with the reason 慢门追焦可能没跟住 (`smeared`); it is still never suggested for rejection, and a frame with nothing sharp at all keeps its old reasons. Before, the panning protection kept these frames without a word. On the same 1,500 frames: 13 are asked about; by eye, at 1:2 crops where the thumbnail could not tell, 12 are smeared cars, an empty track, a pace car or a head in the way, and one (1/160) is soft with some streaking.
- A small learned model (`analyze/learn.rs`): logistic regression on 16 measures (sharpness, share of the burst's best, crisp, streak, exposure against the shoot, clipping, contrast, colour, noise, shutter, ISO, burst size), trained by Newton's method with keeps and rejects weighted equally; each prediction lists the measures that pushed it most. `examples/cull_model.rs` trains it on decisions read from XMP ratings beside the photos and cross-validates by burst. There are no decisions yet to train on: `G:\f1` has no sidecars and the v1 library's 6,496 F1 photos are all unseen.
- Research tools (read only): `profile_scan` (profile spreads and groups of extremes to look at), `dupes_scan` (near-duplicates and moving subjects on a contiguous run), `decode_probe` and `wic_probe` (decode and resize timing), `gpu_bench` (`--features gpu`), `cull_model`, `library_pass` (every judgement over the first share of each shoot in capture order, with samples of each verdict to look at).

Measured:

| Measure | Before | Now |
| --- | --- | --- |
| Thumbnail + preview + measures per photo, all cores (`bench_import`, 50 photos on SSD) | 117–122 ms | 51–54 ms (63–68 with the SIMD resize alone) |
| First preview, cold | 755–767 ms | 310–350 ms |
| Read, decode to proxy and measure, all cores, 1,500 photos from `G:` (`sharpness_scan`) | 106 ms | 38 ms (58 with the SIMD resize alone) |
| Decode to proxy, all cores (SSD) | 95 ms | 46 ms |
| Profile, one core | 50 ms | 34 ms |

Where the time goes now: Huffman decoding of a 45-megapixel JPEG costs about 190 ms per photo on one core whatever the DCT scale (jpeg-decoder 1/8: 195 ms; zune-jpeg, full size: 260 ms). The drive is not the limit: 500 photos (11.2 GB) were read and measured in 27 s, over 400 MB/s, so some of it came from the file cache.

Findings on the library (1,500 frames spread over the three days, then 500 consecutive frames of 3.15):

- Sharpest tile: p5 138, median 578, p95 2,024. With 60/20: 1,487 kept, 6 to look at, 5 rejected; the lowest are real failures. Two files are truncated (`1A0A1969 2.JPG`, `1A0A1988 2.JPG`).
- Panning protection keeps failed pans too (1/60 and 1/80 frames with the car smeared). `crisp` separates them: good pans 6,800–10,000, failed pans, obstructed and empty frames 80–400. A black car lowers it, so it should be compared within a burst. `peak_streak` does not separate them.
- Noise at 1600 pixels follows LED screens and textures, not ISO: sensor noise is averaged away by the downscale. A crop at full resolution would be needed; ISO stands in for now.
- Tilt picks up the track's perspective lines: of no use for motorsport.
- Tone: 1,423 normal, 59 high key, 12 low key (dark tarmac), 3 over-exposed, 1 flat. Median key 0.397.
- Near-duplicates: inside a burst the hash distance to the previous frame has a median of 26 bits; across a burst boundary 31. Runs within 8 bits: 26 runs, 41 of 500 frames. By eye these are the same framing with the cars elsewhere, not duplicates: the moment differs, so they should be grouped, never set aside, and the sharpest tile of such a wide frame is the fence or the crowd.
- First 30 % of each day of G:1 in capture order (`library_pass`, 5,244 photos; `3.15@EOSR5` is a copy of `3.14@EOSR5` and was left out): 4 min 23 s, 50 ms a photo on all cores from G:. Keep 5,137, review 99, reject 8; 77 smeared pans, 93 exposure notes. Checked by eye on samples (all 8 rejects, half the smeared, one in ten reviews and exposure notes, one in fifty keeps, 8 whole bursts): no sharp frame was rejected; the smeared flag is strict on dark cars in shade at 1/80; 3 or 4 of 60 sampled keeps have a small or blurred car with a sharp background, and 2 of 8 bursts pick a frame where the fence, not the car, is sharpest. Both need the subject detector.
- nvJPEG on the RTX 5080 (`nvidia-nvjpeg-cu12` 12.4 from PyPI, not bundled): the card has 1 hardware JPEG engine. Full-size 8192x5464 decodes take 32 ms each in batches (about 31 a second), CPU Huffman with GPU IDCT 33-36 ms however many threads, GPU Huffman 270 ms; pixels differ from Pillow by 0.02 levels on average. That is no faster than WIC on 16 cores; its worth is leaving the CPU free.
- Decoding on the graphics card (`nvjpeg.rs`, 2026-12-06): JPEGs decoded by worker threads of background jobs (`set_gpu_decoding`, set by the app's cache pool) go to the card's hardware JPEG engine through nvJPEG, loaded at run time (`FRAMESCOUT_NVJPEG_DIR`, the program's folder or its `nvjpeg` subfolder); the loupe's own preview requests stay on the CPU. The RTX 5080's engine ignores nvJPEG's scale factor, so a hand-written PTX kernel halves the full-size image on the card as far as the CPU decoders' DCT scaling would before it is copied back. Matches Windows' decoder: pixels 0.24 levels from `jpeg-decoder` on 40 photos, sharpness figures as WIC's. Thumbnail, preview and measures from G: (400 photos, all cores): 42.3 ms a photo against 45.7, process CPU time 67 s against 212. Anything the engine cannot take (grey, progressive, 4:1:1, a bad file) or a missing library falls back to WIC; a CUDA error switches the card off for the session. Not bundled: the 12.x wheel's licence lists nvJPEG as redistributable on Linux only; NVIDIA's current CUDA EULA (13.5) lists `nvjpeg.dll` for Windows, so bundling should use the CUDA 13 build. Two tests; the one that decodes on the card returns early where nvJPEG is absent (CI).
- Moving subject without a model (`dupes_scan`, one run of 500 frames from G:1.15): align the previous and next frames onto a frame (translation search, coarse at 1/4 then fine at 800 pixels; hand-held frames move up to 20 pixels, pans about 200), then look at 16-pixel blocks. With a still camera the subject is what changed both times; when the frame moved more than 40 pixels (a pan) it is instead what stayed put relative to the frame, among blocks with detail both ways (a straight rail looks the same slid along itself, so it cannot show it stayed). Touching blocks are grouped, groups under 3 blocks or softer on average than a fifth of the frame's finest block are dropped, and the sharpest group is the subject. Found in 158 of 381 inner frames (81 while panning). On the 82 frames checked by eye, 39 of 48 boxes sit on the cars (still camera and slow pans); the 9 wrong ones are near foreground, the tyre wall and a banner. Fast-shutter tracking shots mostly get no box: the background is as sharp as the car there, and nothing in the pixels tells them apart. In 10 of 30 same-framing runs the frame with the sharpest subject is not the frame with the sharpest tile.
- GPU JPEG decoding: NVDEC does not decode JPEG; nvJPEG's hardware engine is documented for data-centre parts and reported on an RTX 5090 but not confirmed on the 5080; the libraries may be shipped with an app under the CUDA licence (Attachment A). Not tried: it needs the nvJPEG runtime, which is not installed here.

Checks: 96 Rust tests in `framescout-core` pass, 1 ignored (19 new: profile 6, exposure 5, learned model 4, `crisp` 1, smeared pans 1, Windows decoder 2), plus the GPU agreement test with `--features gpu`, 59 Vitest tests, clippy with warnings as errors (also with `--features gpu`), rustfmt.

Not verified, and open:

- The app was not run; the faster resize, the Windows decoder and the smeared-pan reason are covered by tests, `bench_import` and `sharpness_scan` only (the reason's wording was seen in the browser demo). The Windows decoder runs on the job threads in a multithreaded COM apartment; a thread already in a single-threaded one keeps it. The 400 line comes from one library and was checked by eye on the 13 frames under it, not on the good pans above it beyond thumbnails.
- The profile, exposure notes, the GPU path and the learned model are not stored or shown. The model has never seen a real decision.
- The moving-subject method still boxes a near foreground or a banner now and then, says nothing on fast-shutter tracking shots, and was looked at on one run of 500 frames only. It is a research tool, not wired in.

## Step 5, research — subject detector and a weighted scorecard (2026-12-06)

Pixel maths can find frames where nothing is sharp, but it cannot tell the car from the fence. So this step runs the YOLOX-S detector (`--features detector`, DirectML on the RTX 5080) on the 1600-pixel proxy and judges the frame by what is inside the subject's box. It is research: `examples/subject_scan.rs` and `analyze/scorecard.rs`; the app does not use either yet.

- **Detection.** COCO has no racing cars: YOLOX calls an F1 car `car`, `motorcycle`, `airplane`, `train` or `boat`, so all of these count as vehicles. Small distant cars were missed at 640 pixels. `Detector::detect_tiled` looks again in 640-pixel tiles when no confident vehicle of a twelfth of the frame's width is found. On 600 frames of 3.15 the subject was a vehicle in 572 frames (454 without tiles), a person in 20 and nothing in 8. Speed is 46–61 ms a photo on all cores, with decoding, detection and measures included (each detection call takes 250–350 ms and calls take turns on the card).
- **Choosing the subject.** The detector is often surer of a road car in the background (`car` 0.84) than of the F1 car in front (`motorcycle` 0.38). The subject is therefore the vehicle with the highest confidence × √area × focus. Focus is `crisp` inside the box, from 0.3 (600 or less) to 1.3 (3,000 or more), because the photographer focuses on the subject. Vehicle boxes over 40% of the frame (false boxes spanning the barrier) only count when nothing else is found. Spectators cut by the bottom edge are never the subject.
  - Tried and dropped: taking boxes of 0.5 and up first (this picked the road car), and requiring wide boxes clear of the frame edges (this dropped cars entering the frame and picked distant marshals).
- **Scorecard.** Each photo gets a category and a score out of 100.
  - Categories: car, people, crowd (six or more confident people at least a tenth of the frame tall, not in front of the lens, outweighing the vehicle) and scene (nothing found).
  - Parts, each 0–1 and weighted per category: sharpness (Laplacian peak in the box), crisp (sharp in every direction), size, whole (not cut by the edges), clear (share of the box hidden by spectators in front of the lens) and exposure. Car weights: 25/30/10/5/20/10.
  - The score is the weighted sum. If sharpness, crisp or clear falls under 0.35, the score is capped at 30 + 100 × that value, so good marks elsewhere cannot hide a smeared car or a head in the way.
  - Every part keeps its points and its loss, which serve as the reason.
  - The best score in each burst is the suggested pick.
  - The page `index.html` sorts and filters every photo by score and category, shows the part bars and marks the burst picks.
- **Checked by eye** on contact sheets from three runs of 600 frames (3.15 from the start, 3.15 from frame 4,000, 3.13 from frame 3,000).
  - Under 40: almost all are real failures (smeared pans, spectators' heads, raised hands, empty frames).
  - 95 and up: sharp, whole cars.
  - 40–90: softer or partly hidden cars.
  - Car scores at the 10% / median / 90% points: 54/94/100, 78/96/100 and 81/93/100.
  - The pick by score differs from the sharpest-tile pick in most bursts of three or more (29 of 33 on the first run).
  - Remaining errors: a road car is still sometimes the subject when the F1 car's box is small; paddock crowd shots with a road car score as a cut car; a frame showing a TV screen counts as a car.
- **Duplicates.** `3.14\101EOSR5` holds the first 2,164 frames of `3.15\101EOSR5` (the card was not cleared), as `3.14\100EOSR5` does for `3.15\100EOSR5`.
- **OWLv2 instead of COCO** (`analyze/owl.rs`). This open-vocabulary detector scores image regions against text, here "a photo of a racing car", "a photo of a formula one car" and "a photo of a person". The model is Google's `owlv2-base-patch16-ensemble` (Apache-2.0), in Xenova's ONNX export (614 MB, fp32, recorded in `models/manifest.json`). The queries' CLIP token ids are written into the code, so no tokenizer is needed. `subject_scan` uses it when the model's path contains "owl".
  - Results: on three runs of 600 frames the box sat on the F1 car in every frame of a 120-frame contact sheet. The pickup trucks that YOLOX had chosen are found but no longer chosen, and distant cars get boxes without tiles.
  - Speed: 125–135 ms a photo on all cores; each call takes about 1.4 s, and calls take turns on the card. That is 2.5 times YOLOX.
  - Weaknesses: it boxes drivers in their cockpits and odd parts of the barrier as people (scores 0.1–0.2), so a person almost wholly inside the car's box no longer counts as blocking it. It also treats a car shown on a big screen as a car.
- **Looking at the car closely.** The photo is decoded again at 4096 pixels (`derive::zoom_source`, 2.56 times the proxy). The subject's box is cut out of it, shrunk to at most 1024 pixels so cars of every size are judged at a like scale, and measured. `zoom/` keeps an 800-pixel copy of each close look for the score page; the app would keep it in memory only.
  - `crisp` on the close look separates smeared from sharp cars far better than on the proxy. Over 1,800 cars: under 500 a car was smeared or out of focus, from 1,500 to 3,000 it was mostly usable, and above 3,000 it was sharp. Two exceptions: smooth liveries (the silver Audi, the safety car) and dark cars in shade run lower (sharp ones down to 900), and a car seen through the fence runs higher, because the wire is sharp.
  - The scorecard's smear part uses it, ramping from 300 to 2,000. The Laplacian peak stays on the proxy: on the close look, a sharp close-up with large smooth panels fell to 40.
  - Car scores at the 10% / median / 90% points: 74/95/100, 77/96/100 and 87/97/100. Under 50: 35, 22 and 2 of about 580 cars per run (the last from 3.15 after frame 4,000).
  - The 30 lowest of two runs, checked on the close looks, are almost all smeared or out-of-focus cars, a car on a big screen, recovery vehicles and road cars. 3 or 4 are sharp cars capped because a spectator's head, a hand or a passer-by covers part of the box. All 14 "covered" caps of one run were checked: 12 were real.
  - Tried and dropped: Crété-Roffet's no-reference blur metric on the close look, also limited to the strongest tenth of the edges. The fence's wire is the strongest edge in front of many cars, so it rated blurred cars behind the fence sharp and smooth sharp cars blurred.
- **CLIP judges the close look** (`analyze/clip.rs`, as in CLIP-IQA). OpenAI's CLIP ViT-B/16 (MIT), in Xenova's ONNX export (vision 345 MB, text 254 MB, recorded in `models/manifest.json`), compares the close look with three pairs of opposite captions: "a sharp photo of a racing car" against "a blurry photo of a racing car", "… in focus" against "… out of focus", and "a clear photo …" against "… with motion blur". The text model runs once at load; caption token ids are written into the code. CLIP sees 224 pixels, so the crop from the 4096-pixel decode is cut into up to six square windows of 448 pixels along the car, and the sharpest window counts. `subject_scan` runs it when `FRAMESCOUT_CLIP` names the model folder; the page can sort by it.
  - Cost: 15–20 ms a photo on top of OWLv2 (all six windows in one batch on DirectML).
  - Against the eye on 1,800 cars: the 16 cars with the lowest CLIP score among those the pixel measure called sharp (over 1,200) were nearly all smeared or out of focus behind the fence. The wire had fooled the pixel measure. The highest CLIP scores were all sharp cars. Rank agreement with the pixel measure is 0.61 (Spearman).
  - Where it fails: one car far out of focus scored 0.51; the pixel measure catches it (170). Heavy fence costs a sharp car some CLIP score (0.5–0.6 instead of 0.7–0.9). In hard sun (3.13), sharp-looking cars scored 0.28–0.35, and at full size some showed smeared lettering, so 0.25 to 0.35 is a true borderline.
  - The scorecard's smear part now takes the lower of CLIP (ramped from 0.2 to 0.5) and the pixel measure (log ramp from 150 to 600, which only catches what CLIP misses). Car scores at the 10% / median / 90% points: 47/88/99, 61/95/100 and 50/93/100 (3.15 from frame 0, 3.15 from 4,000, 3.13 from 3,000). Under 50: 63, 36 and 56 cars, against 35, 10 and 22 before CLIP. Most of the new ones are smeared cars the fence had hidden, which had scored 85–100. These figures were recomputed from the run's CSV with the final ramp: a run with an earlier ramp (0.25 to 0.55) matched the binary's own scores, and memory on this machine was too short to rerun.
  - ONNX Runtime allows one environment a process, so the detectors and CLIP now share one (`detect::environment`).

Checks: 103 Rust tests in `framescout-core` pass, 1 ignored (5 new for the scorecard); with `--features detector` 105 pass. Vitest runs 59 tests. Clippy with warnings as errors passes on Rust 1.97 and 1.100 and with `--features detector`; rustfmt passes. `cargo test --workspace` ran with `-j 2`: the default parallel build ran out of page file on this machine.

Not verified, and open:

- The weights and thresholds come from one library, set by eye. They should be fitted to the photographer's own keeps and rejects (`learn.rs` can do that once decisions are stored). The user plans to hand-label part of the library for this.
- CLIP's thresholds were set by eye, and its scores shift with the light (lower in hard sun). Labelled frames should set them, or train a small head on CLIP's embeddings in place of the caption pairs.
- CLIP's redistribution: the repository is MIT, but the model card calls deployed use out of scope, and the ONNX conversion states no licence of its own, so the manifest marks it as pending review.
- Only the subject's box should be decoded, at full resolution: nvJPEG and WIC can both decode a region. That would avoid the second, larger decode of the whole frame.
- OWLv2's redistribution: Google's weights are Apache-2.0, but the ONNX conversion states no licence of its own, so the manifest marks it as pending review. YOLOX's weights are still "development-only-pending-review".
- The app uses neither detector yet. A command-line mode for running a card unattended (for example on a rented PC) is not built.

## Slimming the library — holding folder, subject scores in the app, review by burst (2026-12-06)

Plan: `docs/plans/2026-12-slim-the-library-plan.md`. The goal is to cull the 800 GB library `G:\f1` in the desktop app and move what is not wanted to `G:\确定删除`, which the photographer empties. Tasks 0–5 are built; task 6 (the culling itself) is the photographer's. Nothing here has run in the real window yet.

- **Three faults fixed before real use (task 1).**
  - Importing a folder again no longer drops photo records when a subfolder cannot be read: the scan reports unreadable folders, and records are only removed for folders that were read.
  - Tauri commands that touch the disk or the library are async and run off the main thread; reads use their own SQLite connection; one app-wide lock stops two moves running at once.
  - A finish run is confirmed with a token made from the plan, so what is moved is what was shown. Marks are saved through a serial queue (`src/lib/saves.ts`), so saves cannot overtake each other.
- **The holding folder (task 2, `crates/core/src/holding.rs`).** Rejects (JPEG, RAW, sidecar) move by a same-volume rename to `<volume root>\确定删除\<path below the root>`. Nothing is copied, so no free space is needed, and a batch too large for the Recycle Bin goes through.
  - It is the default; the Recycle Bin can still be picked on the finish page, and the choice is remembered.
  - A name already taken becomes `name (2).JPG`; undo brings every file back to its place; a photo moved halfway is brought back whole.
  - Each move is written to the library before it is made (`finish_files` state 3) and replaced by the real record after the part. If the app dies in between, `Library::settle_moves` (at open and before a plan, a run, an undo or a look at the last run) puts the files that did move on record and hides their photo, so undo returns them; it moves no file itself.
  - The scanner skips any folder named `确定删除`. Cards and network drives have no holding folder and are refused as before.
  - The finish page shows progress in photos, and afterwards the folder's path, file count and size, with a button that opens it in Explorer.
  - Checked on a real drive: the ignored test `a_file_goes_to_the_holding_folder_on_a_real_drive_and_back` passed on `D:` (set `FRAMESCOUT_HOLDING_TEST_DIR`).
- **Duplicate folders (task 3, `dupes.rs`, `examples/dupes_report.rs`).** Compares two folders by content hash, read-only. On `G:`: all 1,512 files (40.2 GB) of `3.14\100EOSR5` are in `3.15\100EOSR5`, and all 4,328 files (91.9 GB) of `3.14\101EOSR5` are in `3.15\101EOSR5`; none differ and none exist only in `3.14`. Both `3.14` folders can go, about 132 GB.
- **Subject scores in the app (task 4, `analyze/subject.rs`).** With `--features detector` (`npm run app` turns it on) and a model file present, a background job runs after the cache job: detector on the 1600-pixel proxy, the subject chosen as in the research, a close look from the 4096-pixel decode, then the scorecard. The result (category, score out of 100, box, parts) is stored per photo in the table `subjects` (migration 7), keyed by the derive key, `SUBJECT_VERSION` and the model's name, so nothing is analysed twice.
  - The model is looked for in `FRAMESCOUT_MODEL`, the app data folder, then `models\owlv2\model.onnx` and `models\yolox_s.onnx` under the working directory and above it. Without a model or without the feature the app works as before and bursts are ranked by the quick sharpness pass.
  - The loupe draws the subject's box (`O`); the inspector lists the category, the score, a bar per part and the points lost, and names the model.
  - CLIP is not used in the app; the smear part uses the pixel measure alone.
  - Measured with `subject_scan` (the same code path) on 60 photos of `G:\f1\3.15\100EOSR5`: OWLv2 on DirectML loaded in 1.8 s, 153.7 ms a photo.
- **Review by burst (task 5, `BurstReview.tsx`, `lib/burstReview.ts`).** `B` in the grid opens it. Each burst is ranked by subject score when every frame has one, otherwise by quick-pass sharpness, and the header says which. The top frames are preselected: 1 of up to 5, 2 of up to 20, 3 of more. `Enter` confirms (kept frames flagged keep, the rest reject, as one undo step) and goes to the next burst.
  - Keys: `[` `]` fewer or more kept, `P` `X` by hand, `U` back to the preselection, `Tab` / `Shift+Tab` next or previous burst, `Space` whole frame or subject, `Z` full size, `Ctrl+Z` undo, `Esc` back. A frame already flagged counts as decided by hand and is not changed by the preselection.
  - A burst's order is settled when it is opened, so scores that arrive later do not move frames under the eye. Holding `Enter` confirms one burst only, and no key reaches the review while the finish page or the card import is in front of it.
- **True 1:1 (`Picture.tsx`).** `Z` in the loupe and in the review loads the camera JPEG itself, read-only through Tauri's asset protocol, and shows one image pixel per screen pixel, starting on the subject; the preview stands in until it is decoded. The shoot's folder is allowed for reading when the shoot is opened.

A fresh reviewer read the whole change. It found no way to lose or overwrite a file. Three faults were fixed, each with a test that failed first: a run dying inside a part left moved files off the record; the review's keys worked behind the finish page and its state went stale after a reload or an undo; holding `Enter` confirmed burst after burst. The smaller findings are listed under "open" below.

Checks: `cargo test --workspace` passes (139 core tests, 2 ignored, and 2 in `src-tauri`); with `--features detector` 141 core tests pass. Vitest runs 80 tests; `tsc --noEmit` is clean. Clippy with warnings as errors passes with and without `framescout/detector`; rustfmt passes. `npm run measure:flips` (headless Edge, RTX 5080, 150 flips): at one flip every 250 ms the median is 22 ms and 95% are within 27 ms (S3 met); with the arrow key held 98.6% are within 50 ms. Cargo ran with `-j 4`.

Not verified, and open:

- The real window was not launched. The subject job, its progress line, the events, the finished and undone finish pages, the holding-folder line and 1:1 from a real source file were seen only as far as tests and the browser demo go (the demo has no holding folder, serves no source files and makes up its subject scores).
- The freeze test for the model (80% of bursts confirmed without a change, plan task 4) needs the photographer's first real cull.
- The "sharpest" badge in the grid and loupe still follows the quick sharpness pass, so it can disagree with the review's order.
- An installer build has the detector feature off.
- From the review, not fixed:
  - While a second model re-analyses a shoot, a burst can be ranked by a mix of both models' scores.
  - The holding folder asks the system for the volume once per file (not timed on a large run).
  - Without an EXIF pixel size, 1:1 uses the preview's width.
  - The hint to use the holding folder also shows on volumes it refuses too.
  - `measure:flips` ran before the review's fixes (they do not touch the loupe) and runs without background jobs.

### Before the first real cull — review findings fixed (2026-12-06)

Six of the review's open findings could cost records or mislead during the cull of `G:\f1`; each now has a test that failed first, except the two in the Tauri layer, which have none.

- Importing a folder takes the same lock as a finishing run, its undo and a card import, and is refused with `shoot-busy` while one of them runs, so an import can no longer drop the records of photos that are being moved.
- The scanner skips `$RECYCLE.BIN`, `RECYCLER` and `System Volume Information` at any depth (any letter case): importing a drive's root neither takes the Recycle Bin's files for photos nor reports those folders as unreadable (`the_system_folders_of_a_drive_root_are_not_photos`).
- Importing the holding folder, or a folder inside it, is refused with `holding-folder` and no shoot is made (`the_holding_folder_is_not_imported_as_a_shoot`). The interface explains both refusals in Chinese.
- Undo from the holding folder treats only a clear "not there" as gone; a read error keeps the entry as failed, so a later undo can try again (`a_held_file_that_cannot_be_looked_at_is_a_failure_not_gone`).
- `dupes_report` refuses the same folder twice and one folder inside the other (`the_same_folder_twice_or_one_inside_the_other_is_refused`).
- A finishing run that fails or is refused (`plan-changed`) starts the shoot's background jobs again; a card import's arrivals keep the detector's name in the inspector.

Checks: `cargo test --workspace` passes (143 core tests, 2 ignored, and 2 in `src-tauri`); with `--features detector` 145 core tests pass. Vitest runs 80 tests; `tsc --noEmit` is clean. Clippy with warnings as errors passes with and without `framescout/detector`; rustfmt passes. The older test that expected an empty shoot from importing the holding folder now expects the refusal.

Not verified: the real window, as above.

### The first shoot prepared for culling — `3.15\100EOSR5` (2026-12-06)

Plan task 4, step 1. `examples/prepare_shoot.rs` does with the app's own code what opening a shoot starts in the background: it imports a folder into the app's library (`%LOCALAPPDATA%\com.framescout.app`), makes every thumbnail, preview and quick score, then runs the subject detector and stores its results. Opening the shoot in the app afterwards finds everything done. It is also the start of an unattended mode for a rented PC.

Run on `G:\f1\3.15\100EOSR5` (1,412 photos, RTX 5080, nvJPEG, OWLv2 on DirectML, 3 threads):

- Import 0.2 s; previews and quick scores 133 s (94 ms a photo); OWLv2 loaded in 2.6 s and looked at all 1,412 photos in 410 s (290 ms a photo, slower than the 154 ms measured on 60 photos with all cores); 546 s in all; nothing failed.
- Categories: car 791, people 526, scene 90, crowd 5. Scores: 0–19: 3, 20–39: 209, 40–59: 64, 60–79: 106, 80–100: 1,030.
- The folder's 1,512 files had the same names, sizes and modification times before and after; no holding folder was made. The cache grew to 1.3 GB on `C:`. The library was copied to `backup-2026-12-06-before-prepare\` before the run.

The machine was at its commit limit (46.1 of 47.3 GB committed with 8.8 GB of RAM free; fixed 16 GB pagefile). Two earlier runs, with 15 threads and with 4, died with "memory allocation failed" before the photographer closed other programs; the run above peaked at 2.49 GB with 0.75 GB of commit to spare. The app's background jobs use one thread per core but one and can fail the same way: cull with other programs closed, or with a system-managed pagefile.

Next: the photographer culls this folder with `B` and the 80 % freeze test of plan task 4 is counted.

### The rest of the library prepared — `3.15\101EOSR5` and `3.13` (2026-12-07)

Same tool, 2 threads, restarted after each crash; a photo's result is stored as soon as it is worked out, so a rerun only takes the photos left.

- `G:\f1\3.15\101EOSR5`, 5,902 photos: previews and quick scores 840 s (142 ms a photo). Subjects took three runs: the first two died with "memory allocation failed" (4,759 then 350 more photos stored); the third did the last 793 in 261 s (329 ms a photo). All 5,902 have a subject score. Categories: car 5,621, people 194, scene 49, crowd 38. Scores: 20–39: 278, 40–59: 141, 60–79: 336, 80–100: 5,147.
- `G:\f1\3.13` (one folder, `100EOSR5`), 8,000 photos in one run: previews 1,463 s (183 ms a photo), subjects 2,421 s (303 ms a photo), 3,893 s in all, peak 2.42 GB with 0.98 GB of commit to spare. 7,960 have a subject score. Categories: car 6,321, scene 858, people 778, crowd 3. Scores: 20–39: 621, 40–59: 237, 60–79: 484, 80–100: 6,618. The 40 that failed are all `… 2.JPG` copies (`1A0A1981 2.JPG` and on) whose file ends early ("failed to fill whole buffer"): damaged copies on the drive, left untouched.
- The three folders' files had the same names, sizes and modification times before and after; no holding folder was made on `G:`.
- `3.13\100EOSR5` was first imported on its own and found nothing new, because its photos belong to the shoot `G:\f1\3.13` imported on 2026-11-17. That left an empty shoot "3.13 · 100EOSR5" in the library, still there.
- The Bash tool of the agent sees an old copy of `%LOCALAPPDATA%\com.framescout.app` (an overlay); read the library through PowerShell.

Why the graphics card sits mostly idle (`nvidia-smi dmon` during the run: about 80 % for a second, then 3–4 seconds near 5 %). `subject_scan` on 40 photos of `3.15\100EOSR5`: on 1 thread a photo takes 650 ms, of which the detector call (its resize included) is 141 ms; the rest is processor work, decoding the 45-megapixel JPEG twice (the proxy, then 4,096 pixels for the close look) and the sharpness measures. On 4 threads a photo takes 199 ms and the calls queue for the card (one session behind a lock, one photo a call). So the card waits for the processor, and the run used 2 threads only because of the commit limit.

### The whole `G:\f1` library prepared (2026-12-07)

With the decode-once detector below, `prepare_shoot` on 4 threads, first attempt, no crash:

- `G:\f1\3.14` (`100EOSR5` and `101EOSR5`, one shoot), 3,576 photos: previews and quick scores 378 s (106 ms a photo), subjects 465 s (130 ms a photo), 850 s in all, peak 2.55 GB with 2.61 GB of commit to spare. All scored. Categories: car 2,839, people 615, scene 117, crowd 5. Scores: 0–19: 3, 20–39: 380, 40–59: 160, 60–79: 293, 80–100: 2,740.
- `G:\f1\视频\Camera01`, 29 phone photos: all scored in 7 s (car 11, people 12, scene 6).

The library now holds every photo of `G:\f1` (the `视频` folder's videos aside) with a subject score: 18,879 of 18,919, the 40 missing being the damaged `… 2.JPG` copies in `3.13`. The 60 `._*.JPG` files in `3.13` are macOS metadata, rightly not photos. The folders' files had the same names, sizes and modification times before and after; no holding folder was made. The scores are in the library, so the cull needs neither the graphics card nor the model: `photos()` returns stored subjects whatever detector the machine has, and a shoot with nothing pending never loads one.

### The subject detector decodes each photo once (2026-12-07)

`analyze::subject::look` decoded the camera JPEG twice: at preview size for the 1,600-pixel proxy, then at 4,096 pixels for the close look at the subject (95 % of photos have one). For a 45-megapixel frame the decoder's scaling gives half size for both requests, so the two decodes were the same image. It now decodes once at 4,096 and makes the proxy from that (`derive::proxy_of`), bit for bit the proxy it made before (test `the_proxy_of_the_close_decode_is_the_proxy_of_the_source`, an 8,192-pixel-wide JPEG, upright and turned).

The new `examples/subject_recheck.rs` looks again at photos the library has results for and compares. With nvJPEG on, the R5 photos:

| | before (the runs above) | now |
| --- | ---: | ---: |
| `3.13`, 300 photos, 2 threads | 303 ms a photo | 210 ms |
| `3.15\101EOSR5`, 300 photos, 4 threads | 329 ms (2 threads) | 126 ms, card busy 68 % on average, peak 1.09 GB |

Every photo kept its category and score exactly, and no burst's best photo changed: the model on DirectML gives the same answer for the same pixels. Stored results stay valid, so `SUBJECT_VERSION` is unchanged.

Tried and dropped: the proxy from the 2,560-pixel preview already in the cache. A little faster (207 against 243 ms on 200 photos of `3.15\100EOSR5`), but the preview's own JPEG compression moved 3 of the 200 photos by 25 to 48 points at the line between car and people, and changed the best photo in 4 of 48 bursts (3 of them near ties). The labels tune the scorer, so results must not drift with how the pixels were read.

Threads against speed, `subject_recheck` on 240 photos of `3.14` (each run identical to the stored results):

| threads | ms a photo | card busy | peak memory |
| ---: | ---: | ---: | ---: |
| 3 | 149 | 64 % | 1.06 GB |
| 4 | 119 | 76 % | 1.22 GB |
| 6 | 119 | 77 % | 1.20 GB |
| 8 | 120 | 76 % | 1.39 GB |

From 4 threads the detector's calls, which take turns on the card, are the limit. The app's subject job now has at most 4 photos in hand (`SUBJECT_THREADS` in `src-tauri`), not one per core but one: no faster with more, and 15 threads' worth of 4,096-pixel decodes is what runs a machine at its commit limit out of memory. `prepare_shoot` already defaults to 4. Next for speed is the model's own time on the card (a batch of photos a call, or another execution provider), checked with `subject_recheck` for unchanged results. A camera whose frames the decoder scales differently for the two sizes (a 24-megapixel frame: half for the proxy, full size for 4,096) now gets its proxy from the larger decode: slightly different pixels, so its results would differ a little from a run before this change (the library holds none).
