# FrameScout

Windows desktop photo-culling app (Tauri 2): logic in `crates/core`, thin commands in `src-tauri`, React UI in `src`.

`npm run verify` must pass before work is called done. It runs `scripts/repo-rules.ts`, which enforces the file-safety, local-first and interface-copy rules; change a rule there on purpose, never work around it.

What the checks cannot judge:

- Never permanently delete a photo. Rejects move only after the user confirms a batch, and every move can be undone. FrameScout never deletes anything inside the `确定删除` holding folder; the user empties it.
- AI only proposes: each suggestion shows its reason and is reversed in one action; a human decision always wins.
- Browsing never waits on background work.
