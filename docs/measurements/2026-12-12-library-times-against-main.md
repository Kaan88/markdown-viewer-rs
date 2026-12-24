# The notes' times read on their own thread (branch `feat/p3-library`) against `main`

Measured 2026-12-12 on the Windows PC, 9 interleaved runs (order A,B alternating) of two
release builds made with `cargo +1.99.1 build --release --locked -p mdview` in two folders:
A is `origin/main` at `f2d9b1b` (a scratch clone, untouched), B is this branch with the
notes' times read on a thread of their own (D-006; the head before this change, measured the
same way the same day, is in `2026-12-12-library-against-main.md`). The launch is
`--behind --no-session --files --notes` on a small document, so the Notes face reads the
library as the window starts: a 300-note library in one group, its files on disk, the same
scratch settings, mdedit settings and `LOCALAPPDATA` for every start. The first frame is the
trace's own figure, memory is the process's private bytes after 3 s, then the window is
killed.

```
                                    A         B      B-A    A range / B range
  first frame ms                425.8     430.0     +4.2   400.1-1228.1 / 389.3-462.7
  private KiB at 3 s           16,972    17,344    +372    16,932-17,080 / 17,260-17,528
```

**The PC was quieter this time**: the processor reported 21 % load as the runs began (the
same-day measurement of the library work against main, taken hours earlier, had 76 % and
16 build processes; its first frames run 100 to 300 ms higher than these for it). A's one
outlier (1228 ms) is that machine's noise; B's spread is a quarter of A's.

**What the numbers say.** The first frame is level within the noise (medians 425.8 and
430.0 ms), and B no longer pays the times read on the way to it: the 300 files' look and
the log run on the job's thread while the window draws and waits for events. Memory is
+372 KiB for the times of the 300 notes, the arranged copy and the job — inside the
30 MiB budget. The wake is the job's one end-of-work wake: no polling timer, nothing at
idle (the window killed after the read shows 0 CPU between events, as A's does).

**Not measured**: a keystroke and a scroll frame (unchanged paths); the pane's draw asks
the times one hash look-up per row and one `now` per frame, as before this change; Linux
and macOS.
