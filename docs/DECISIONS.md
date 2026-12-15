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

## D-002 — 2026-12-11 — Where the library's order is kept, and what the toolkit chose that the owner should know

**Decision.** The library's sort and the groups' dragged order are the toolkit's
`library::order`, kept in `library.ini` in the library folder, beside the group files; last
opened is a log in the same folder, `opened.ini`, shared with mdedit (so both apps show the same
"last opened" and it travels with the folder; separate from `library.ini` so the frequent writes
of opens never put the owner's chosen order at risk). A note's manual place is its line's order
in its group file: no new data, and a note added later goes at the end of its section. Sections
keep the order they are written in — the sorts reorder notes inside sections and the groups,
never the sections. "Created" is the file system's creation time: Windows saves keep it, and on
macOS and Linux a save that renames a new file over the old one gives the note a new creation
time, so "created" reads as the last such save there. A library with no `library.ini` reads
exactly as mdview 1.3.0 read it (manual, groups by file name, notes as written); neither file
is a `.md` file, so no reader of the library takes either for a group.
**Why.** The toolkit's choices (#363), kept by both apps; recorded here so mdview's owner finds
them without reading the toolkit's notes.
**Overturned by.** The toolkit changing where the order is kept, or the owner wanting the
order in an app's settings instead of with the folder.
**From.** The toolkit's `docs/features/library-sort-ages-manual.md` at `2fe67cb`, "Where things
are kept, and why". mdedit records the same choices as its D-328 (the sort in the Notes head,
kept in `library.ini`), D-329 (opens in `opened.ini`), D-330 ("created" is the birth time,
which a save on macOS and Linux renews) and D-331 (the manual drag between rows).

## D-003 — 2026-12-11 — The sort menu speaks English, because mdview does

**Decision.** The menu of sorts lists `Sort::ALL` by `Sort::label()` ("Name", "Last changed",
"Last opened", "Created", "Manual"), the toolkit's words, without a translation layer of
mdview's own: mdview's every string is English, and the brief's "in every language mdview has"
is that one.
**Why.** mdview has no other language to speak; adding strings of its own for the same five
words would only drift from the toolkit's labels.
**Overturned by.** mdview gaining a second language (then the five labels go into its
translations beside the rest of its words).
**From.** The brief of 2026-12-11 ("Words: mdview's own strings, in every language mdview
has"); `strings` in `bins/mdv-app/src/commands.rs`, which has English only.

## D-004 — 2026-12-11 — The age takes the note row's right end, where the note's folder was

**Decision.** mdview's note rows show the note's folder at the right end, not the group's name
as mdedit's do, so the age (D-307 in mdedit's numbering) takes that place: the age at the right
end, greyed, whenever the library's times know the note, and the folder again where there is no
age (a note whose file is gone). Groups and sections keep their home folder at the right. The
palette keeps the group and section in a note's hint, as search results do.
**Why.** One secondary text per row, as mdedit's pane has; the folder of a note that is there
is told by the tree it sits under, while the age is not told anywhere else.
**Overturned by.** The owner wanting both (the age beside the folder, or the folder beside the
age, room allowing), or the pane growing a group name per row.
**From.** The brief of 2026-12-11, item 3: "if the pane shows no group name per row, put the
age at the row's right end, greyed; say which". mdedit took the same trade (the age where the
note's folder was; the search naming the group) as its D-327.

## D-005 — 2026-12-11 — The drag stays in the pane, and the writes go through the toolkit

**Decision.** The Manual sort's drag is the toolkit's `dnd::Drag`: armed by a press on a note or
group row (the Manual sort only), started past the system's threshold, with the drop line and
the held row's ghost drawn inside the pane's rows (clipped there, so a frame's damage never
leaves the pane), ended by a release, Escape or a lost press in the window's one
`press::let_go_all` list. Into another group the new place is written first and the old line
second, so that whatever goes wrong the note is listed somewhere; a half move is said plainly
in the status strip. The group files are read decoded (a byte order mark kept, a file that is
not UTF-8 text refused) and written through `files::replace`, with the new text checked to read
back as the old notes plus the move — the same care as adding a note, and only the toolkit's
writers change the notes' lines. A drop where the row already stands writes nothing and says
nothing. Left out: dragging by keyboard, auto-scroll at the pane's edges while the pointer
holds there, and a drop *onto* a group from another sort.
**Why.** The toolkit's rules for a held press (CLAUDE.md), and the owner's rule that library
files are written only through the toolkit's functions.
**Overturned by.** The pane growing taller than its window in practice (then the drag wants
auto-scroll), or the owner wanting drags across sorts.
**From.** The brief of 2026-12-11, item 5; the toolkit's `dnd` module note and
`docs/features/library-sort-ages-manual.md` at `2fe67cb`. mdedit's drag is its D-331, the same
model beside the same writers.

## D-006 — 2026-12-12 — The notes' times are read on a thread of their own; the rows keep the order they had until the read lands

**Decision.** `Times::read` (a look at every listed note's file, and the log of opens; 42 ms
with 312 notes in mdedit) runs on the toolkit's `job::Job` when the window can be woken, not
on the window's thread: the face is on the launch path when it shows at start. `Notes::load`
builds its rows at once from the times already known — after a Refresh, the ones it showed;
on the first read, none, under which every sort is stable, so the pane shows the written
order — and the rows follow the new times when the read lands, on the job's one wake (no
polling, nothing at idle). Only the newest read's result is ever taken: a newer read lets an
older go, and a wake from it applies nothing. Without a wake — a `--shot` render, a test,
`--no-session` runs that draw without a loop — the read is done in line, where it always was,
so the shots keep their times at once; mdedit reads them in line there too.
**Why.** The launch budget is the window's, and the read is the library's largest; one
rearrange when the times land beats two (reorder to the written order, then to the times
again), and the written order is what every reader of mdview 1.3.0 saw.
**Overturned by.** A reader complaining that a time sort shows the written order for a
moment at the first read (then the pane says so, or holds the rows back until the times
land).
**From.** mdedit's `library_times_start`/`library_times_take` (its app/library.rs), read at
the owner's asking; mdview's own background load (`workspace/load.rs`, PR #22) for the wake
and the job. mdedit's decisions of the same shape are its D-327 to D-331.

## D-007 — 2026-12-12 — A picture of the page opens whole in the diagram zoom view; the cap on wherever pages are drawn

**Decision.** The list-picture cap (the toolkit's #366) is on for every page mdview draws:
the workspace's renderer and the presentation's, not only the reading view — a slide and a
page show the same picture the same way. In the reader, a click on a loaded picture
(the renderer's `Hit::image`) opens the existing diagram zoom view with the full-size
raster from `image_pixels`. A linked picture follows its link. The pointer shows a hand
over a picture, as it does over a diagram. A raster lost after its hit is reported as
unavailable. Double and triple clicks use the renderer's selection anchor so they stay
within the picture's own text block.
**Why.** Diagrams and unlinked pictures in the reader share one zoom view, including
panning, wheel, Esc and the origin check.
**Overturned by.** The owner wanting pictures (or only capped ones) to carry a distinct
cursor, or the presentation's slides to take picture clicks too (their input is the
presentation's own).
**From.** The brief of 2026-12-12, item 2; the toolkit's `docs/features/list-pictures.md`
("mdview wires the click to its zoom view and decides its own cursors").

## D-008 — 2026-12-12 — The library's refusals are said in mdview's words, and an unlogged open is a wake

**Decision.** The toolkit's F17 refusals (`Order::write` and `record_open` leaving a
foreign or unreadable `library.ini` / `opened.ini` as it is, with an `io::Error`) are shown
in mdview's words, not the toolkit's: "…was not written by mdview or mdedit, so it was left
as it is." — the toolkit's text names the file a second time and says "the app". The
refusal is told apart by `ErrorKind::InvalidData`; every other error keeps the framing it
had ("…could not be kept in <path>: <why>"). `record_open` runs on a worker, so its
refusal comes back as a new `Wake::LibraryLog(String)` and the strip shows it — the worker
never swallowed an error silently again. Where the toolkit's `create_new` `Unsupported`
(#371, a drive with neither a no-replace rename nor hard links) reaches mdview through
these same writers, its own words show through the same paths: an `Unsupported` is not an
`InvalidData`, so it keeps the generic framing, writes nothing, and cannot panic.
**Why.** The strip is mdview's voice (its F5/F8 refusals name the file once, in the
viewer's words), and an error that reaches the window from a worker has exactly one door:
a `Wake`.
**Overturned by.** The owner preferring the toolkit's own text verbatim (then the
`InvalidData` arm goes and the generic framing stays).
**From.** The brief of 2026-12-12, item 3; the toolkit's `docs/features/library-sort-ages-manual.md`,
"The review's fixes" (F14, F17), and `own.rs`'s refusal text at `3e8f27b0`.

## D-009 — 2026-12-14 — Coordinate the notes library with mdedit from a worker

**Decision.** Order, group and open-log changes share the toolkit library lock. Run edits
on the library worker, including retries after a busy result. The window displays only
the committed result. Retain each open's original time. For a drag between groups, pass
both exact UTF-8 bodies and BOM flags to one toolkit listing move and reload both groups
if it reports a published destination.

**Why.** The two apps share the same library. A drop needs both group revisions, and an
open is still an open when the log had to wait for another writer.

**Overturned by.** A different protocol for coordinating the two apps' writes.

**From.** Toolkit `0cb5ec49`, `docs/features/release-library-run-writes.md`.
