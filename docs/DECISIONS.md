# Decisions

What has been decided about mdview: what it is, what it will and will not do, and how the work
is done. How a part is *built* is in `docs/HANDOFF.md` and the code; this file is for the
choices that someone could otherwise make again, differently, without knowing. mdview got this
file when its notes library began to be written to (phase 3 of the 2026-12 work plan); before
that, its decisions live in the HANDOFF sections for the branches that made them.

**The rules of this file.**

- It is appended to, never edited. An entry's text does not change after it is written.
- A decision that changes gets a **new entry** that says which one it replaces. The only thing
  ever added to an old entry is one line: "Replaced by D-0xx".
- Numbers are never reused.
- Every entry has the date, the decision, why, what would overturn it, and where it came from.
- "Waiting" means it was taken on the owner's behalf and the owner has not said yes. When they
  answer, add a line with the date ("Confirmed", or "Replaced by D-0xx"). Until then it is the
  default, and it is built on.
- Before deciding anything, search this file. If it is here, follow it or bring it to the owner.

---

## D-001 — 2026-12-11 — The toolkit pin moves to `2fe67cb` for the library's sorts and ages

**Decision.** Every `mdshared-*` dependency in `bins/mdv-app/Cargo.toml` (eight keys, the
macOS `exchange-required` one included) and `bins/mdv-bench/Cargo.toml` (three) moves from
`ce0a195568db937bee836fa49721000bef936e16` to
`2fe67cbd8fd5492382b2a7a852de3c214df223a5`, the toolkit's `main` of 2026-12-11 (merge of #363
library sort at `b32cdc4`, then #364 new notes, which mdview does not use). The winit and
softbuffer forks stay at `62fa727` and `dd18fec`.
**Why.** #363 is the model the library sort, ages, last opened and manual order are built on
(`library::order`, `library::times`, `fmt::age`, `tree::note_drop` / `group_drop`); the pin
moves on purpose (CLAUDE.md, "Move the pin on purpose") rather than copying the model.
**What came with it.** Only `crates/mdshared-app` changed in `ce0a195..2fe67cb`; no
deprecation was added, no Cargo feature, no warning at `-D warnings`, no `allow` added.
`Cargo.lock` moves the ten `mdshared-*` source revisions and nothing else: no crate is added,
removed or moved; two packages' dependency lines shift inside versions already in the tree
(`cssparser-macros` names syn 3.0.9 beside syn 2, `serde-saphyr` names base64 0.23.1 beside
base64 0.22). All 224 shots of `tests/shots.sh` are byte-identical between the two pins.
**Overturned by.** The toolkit pin moving back, or a deprecation in the range that mdview
adopts instead of porting.
**From.** The brief of 2026-12-11; the toolkit's `docs/CHANGES.md` for 2026-12-11 and
`docs/features/library-sort-ages-manual.md` at `2fe67cb`.
