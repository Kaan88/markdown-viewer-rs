# The toolkit pin 2ce2ec5 against 7613c96

Measured 2026-12-11 on the Windows PC, 9 interleaved runs (order alternated each run) of two
release builds made with `cargo +1.99.1 build --release --locked -p mdview -p mdshared-md-engine
--bins` in the same worktree: A is `origin/main` at `ea8466a` (toolkit `7613c96`) with this
branch's shot flag `--focus-setting` (not on the launch path), B is the branch `deps/toolkit-main`
(toolkit `2ce2ec5`). `fixtures/showcase.md`, the default window, `--no-session` and `--behind` on
every start, and for every start a fresh scratch folder named by `MDVIEW_SETTINGS`,
`MDEDIT_SETTINGS` and `LOCALAPPDATA`. Per run and build, as in
`2026-11-30-1.3.0-against-1.2.2.md`: a start with `MDVIEW_STARTUP_TRACE` (first frame = the stage
"first frame drawn and presented hidden"; private memory and working set at 3 s; CPU from 3 s to
6 s; then closed), and a start with `--scroll-steps 300`. The script (Python, `GetProcessMemoryInfo`
and `GetProcessTimes`) was kept outside the repository.

```
                                    A         B      B-A   A range / B range
  first frame ms               168.80    137.90   -30.90   100.60-465.60 / 122.50-428.20
  window shown ms              172.20    145.90   -26.30   103.00-468.40 / 126.20-431.00
  private MiB at 3 s            26.00     26.02    +0.02   25.80-26.18 / 25.58-26.40
  working set MiB at 3 s        44.64     44.64    +0.00   44.43-44.85 / 44.39-45.08
  cpu 3-6 s ms                   0.00      0.00    +0.00   0.00-0.00 / 0.00-0.00
  scroll median ms               1.50      1.58    +0.08   1.02-1.75 / 0.92-1.82
  scroll p90 ms                  2.75      2.58    -0.17   1.86-3.09 / 1.74-4.93
  scroll max ms                 60.45     54.34    -6.11   40.84-523.03 / 37.66-269.37
```

**The PC was busy** with other sessions' builds the whole time: total CPU 52 % with 15 cargo and
rustc processes before the runs, 82 % with 19 after. Every first-frame figure, of both builds, is
far above the 64 to 80 ms of the quiet runs of 2026-11-30, and the spread (100 to 466 ms) is the
load's, not the builds'; B's lower median is noise. This PC also has a faulty CPU core (WHEA
errors).

**Verdict.** Private memory, working set and CPU at idle are level (within 0.1 MiB; no CPU at
idle in either), and inside the budgets (private memory under 30 MiB, no CPU at idle). The scroll
frame's median and p90 are level and under 4 ms. The first frame could not be judged against the
100 ms budget on this loaded machine; the two builds are level within the noise, and nothing new
runs on the launch path (the pin move adds no call; `FileWatcher::new` now builds `notify` 9's
watcher). Not measured: Linux and macOS.

Release `mdview.exe`: 10,409,984 bytes (A) to 11,026,944 (B), +602.5 KiB (+5.9 %), the toolkit's
growth. `mdview-engine.exe`: 26,117,120 to 26,349,568 (+227 KiB).
