# FrameScout

Windows desktop photo-culling app (Tauri 2): logic in `crates/core`, thin commands in `src-tauri`, React UI in `src`.

`npm run verify` must pass before work is called done. It runs `scripts/repo-rules.ts`, which enforces the file-safety, local-first and interface-copy rules; change a rule there on purpose, never work around it.

What the checks cannot judge:

- Never permanently delete a photo. Rejects move only after the user confirms a batch, and every move can be undone. FrameScout never deletes anything inside the `确定删除` holding folder; the user empties it.
- AI only proposes: each suggestion shows its reason and is reversed in one action; a human decision always wins.
- Browsing never waits on background work.

## Feature freeze (from the 2026-12-15 review)

Seven weeks of building had freed 0 GB: no photo had been kept or rejected. Until the library holds a finish batch for a shoot other than the `3.14` duplicates, and the trial conditions at the top of `PLAN.md` are met, the builder is held as well as the owner:

- Only fixes that make the trial safe or measurable. No new interface, model, threshold change, re-detection of the whole library, installer, release or CLI.
- Every commit names the trial step it unblocks on an `Unblocks:` line.
- When a deadline in `PLAN.md` passes unmet, development stops and the repository is archived as it is; no new plan is written.

Only the owner lifts this, in their own words.
