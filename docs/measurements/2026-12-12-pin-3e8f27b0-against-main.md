# The pin `3e8f27b0` with pictures in lists and the library writers' fixes against `main`

Measured 2026-12-12 on the Windows PC, 9 interleaved runs (order A,B alternating) of two
release builds made with `cargo +1.99.1 build --release -p mdview -p mdshared-md-engine
--bins` in two trees: A is `origin/main` at `d31aa84` (toolkit `2fe67cb`, a scratch clone,
untouched), B is this branch's head (toolkit `3e8f27b0`, the list-picture cap on, the
library writers' fixes adopted). `fixtures/showcase.md` — each tree its own copy, the file
identical in both — the default window, `--behind --no-session` on every start, and for
every start a fresh scratch folder named by `LOCALAPPDATA`, with `MDVIEW_SETTINGS`,
`MDEDIT_SETTINGS` and `MDV_ENGINE` unset; `MDVIEW_TRACE=1` gives the first frame, private
bytes are the process's `PrivateUsage` at 3 s, then the window is killed. The harness is
outside the repository (Temp, `measure.py`).

```
                                  A         B      B-A    A range / B range
  first frame ms               82.9      80.4     -2.5   78.8-117.1 / 76.9-96.6
  private KiB at 3 s        26,708    26,727     +19    26,508-27,052 / 26,444-26,972
```

**How busy the PC was**: the processor reported 45 % load as the runs began, with 3 cargo
and 8 rustc processes of other sessions building throughout; A's slowest first frame
(117 ms, its first run) is that noise, and B's spread is half A's.

**What the numbers say.** The first frame is level within the noise (medians 82.9 and
80.4 ms) and inside the budget (under 100 ms): the cap's opt-in costs nothing on a page
with no pictures in list items (one `Option` check per inline box in the renderer's layout,
per the toolkit's note), and the library fixes touch no launch path. Private memory is
level (+19 KiB median, both medians 26.1 MiB, under the 30 MiB budget). Nothing new runs
at idle: the only new worker is `record_open`'s, which existed already (its error now
sends one wake when it fails, and a plain launch with no library never starts it). The
page without pictures in list items draws byte for byte what `main` draws (all 230 shots
of `tests/shots.sh` at `3e8f27b0` before the fixture was added are byte-identical to
`main`'s), so the scroll and keystroke paths are unchanged; not measured here. Linux and
macOS not measured.

Release `mdview.exe`: 11,375,616 bytes (A) to 11,417,600 (B), +41 KiB (+0.4 %).
`mdview-engine.exe`: 26,349,568 at both.
