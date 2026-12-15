# Files read off the interface thread (branch `feat/background-load`) against `main`

Measured 2026-12-11 on the Windows PC, 9 interleaved runs (order alternated each run) of two
release builds made with `cargo +1.99.1 build --release --locked -p mdview -p mdshared-md-engine
--bins` in the same worktree: A is `main` at `1dd8506`, B is the branch's head (the file read and
parsed on a worker, the first frame waiting for it up to 400 ms after launch).
`fixtures/showcase.md`, the default window, `--no-session` and `--behind` on every start, and for
every start a fresh scratch folder named by `MDVIEW_SETTINGS`, `MDEDIT_SETTINGS` and
`LOCALAPPDATA`; the same script and method as `2026-12-11-toolkit-pieces-against-main.md` (kept
outside the repository).

```
                                    A         B      B-A   A range / B range
  first frame ms                80.40     77.10    -3.30   75.00-164.60 / 74.50-98.70
  window shown ms               82.90     79.30    -3.60   76.90-167.40 / 76.60-101.40
  private MiB at 3 s            26.02     26.07    +0.05   25.86-26.17 / 25.81-26.20
  working set MiB at 3 s        44.77     44.80    +0.03   44.60-44.96 / 44.64-44.91
  cpu 3-6 s ms                   0.00      0.00    +0.00   0.00-0.00 / 0.00-0.00
  scroll median ms               0.81      0.89    +0.08   0.73-1.54 / 0.75-1.25
  scroll p90 ms                  1.47      1.57    +0.10   1.40-2.46 / 1.42-2.21
  scroll max ms                 28.76     25.28    -3.48   23.65-64.97 / 23.88-35.30
```

**The PC was busy**: other sessions' builds ran throughout (6 cargo and rustc processes before
the runs, 8 after). A's slowest first frames (165 and 113 ms) came with that load.

**What the launch does now.** In every B run the trace reads "document read and parsed" 19.6 to
26.9 ms after launch, right after "surface": the worker had read and parsed the showcase while the
event loop and the window were made, so the first frame waited for nothing and showed the page,
as A's does. The workspace stage takes 1.0 ms in both (the showcase's read is about a
millisecond; it moved from that stage to the worker).

**Verdict.** Level within the noise and inside the budgets: first frame under 100 ms (medians 80
and 77 ms), private memory 26.0 and 26.1 MiB (under 30), no CPU at idle, the scroll frame's
median and p90 under 4 ms. What is new on the launch path is one thread started for the read
(the toolkit's `job::Job`) and an `Arc` of the notes' settings. Not measured: a large file or a
slow disk, where the window now shows its tab instead of waiting; Linux and macOS.

Release `mdview.exe`: 11,166,720 bytes (A) to 11,192,832 (B), +25.5 KiB (+0.2 %).
`mdview-engine.exe`: 26,349,568 at both.
