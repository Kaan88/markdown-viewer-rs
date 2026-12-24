# The toolkit's pieces (branch `feat/toolkit-pieces`) against `main`

Measured 2026-12-11 on the Windows PC, 9 interleaved runs (order alternated each run) of two
release builds made with `cargo +1.99.1 build --release --locked -p mdview -p mdshared-md-engine
--bins` in the same worktree: A is `main` at `96687e9` (toolkit `2ce2ec5`), B is the branch's head
(toolkit `ce0a195`, frosted menus, the bars' pointer, the toolkit's toasts, the guarded updater,
`press::let_go_all`). `fixtures/showcase.md`, the default window, `--no-session` and `--behind`
on every start, and for every start a fresh scratch folder named by `MDVIEW_SETTINGS`,
`MDEDIT_SETTINGS` and `LOCALAPPDATA`; the same script and method as
`2026-12-11-toolkit-2ce2ec5-against-7613c96.md` (kept outside the repository).

```
                                    A         B      B-A   A range / B range
  first frame ms                87.30     81.10    -6.20   77.40-114.80 / 78.00-88.30
  window shown ms               89.70     84.00    -5.70   79.70-116.80 / 80.00-90.50
  private MiB at 3 s            26.00     26.05    +0.05   25.79-26.22 / 25.75-26.22
  working set MiB at 3 s        44.75     44.70    -0.05   44.53-45.54 / 44.51-45.64
  cpu 3-6 s ms                   0.00      0.00    +0.00   0.00-0.00 / 0.00-0.00
  scroll median ms               0.93      0.89    -0.04   0.80-1.11 / 0.85-0.96
  scroll p90 ms                  1.72      1.61    -0.11   1.47-1.93 / 1.56-1.73
  scroll max ms                 29.35     27.67    -1.68   27.72-40.44 / 25.29-35.82
```

**The PC was somewhat busy**: other sessions' builds ran throughout (total CPU 36 % with 7
cargo and rustc processes before the runs, 28 % with 9 after). A's slowest first frame (115 ms,
its first run) is the load's.

**Verdict.** Every figure is level within the noise and inside the budgets: first frame under
100 ms (medians 87 and 81 ms), private memory 26.0 MiB (under 30), no CPU at idle, the scroll
frame's median and p90 under 4 ms. Nothing new runs on the launch path: a frosted menu takes
its copy only when a menu opens, the bars' pointers are plain state, the toasts are made when a
message comes, and the updater's session is made on the updater's launch step, which a
`--no-session` start skips (a start with a session makes it once: `installed_files` was already
called there, and `Guarded::new` reads the executable's file identity). Not measured: Linux and
macOS.

The frame that opens a menu is measured apart, in `docs/HANDOFF.md` ("Frosted menus").

Release `mdview.exe`: 11,026,944 bytes (A) to 11,165,696 (B), +135.5 KiB (+1.3 %).
`mdview-engine.exe`: 26,349,568 at both.
