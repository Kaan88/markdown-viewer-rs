# The notes library at launch (branch `feat/p3-library`) against `main`

Measured 2026-12-12 on the Windows PC, 15 interleaved runs (order A,B alternating) of two
release builds made with `cargo +1.99.1 build --release --locked -p mdview` in two folders:
A is `origin/main` at `f2d9b1b` (a scratch clone, untouched), B is this branch's head
(`7ca305d`). The launch is `--behind --no-session --files --notes` on a small document, so the
Notes face reads the library as the window starts: a 300-note library in one group (its files
on disk), the same scratch settings, mdedit settings and `LOCALAPPDATA` for every start (the
method of `2026-12-11-background-load-against-main.md`, on the same launch path). The first
frame is the trace's own figure, memory is the process's private bytes after 3 s, read by
PowerShell, then the window is killed.

```
                                    A         B      B-A    A range / B range
  first frame ms                588.8     536.9    -51.9   404.5-1318.8 / 416.0-1313.7
  private KiB at 3 s           16,996    17,100    +104    16,912-17,040 / 16,932-17,172
```

**The PC was very busy**: 16 cargo, rustc and mdedit processes of other sessions ran
throughout, and the processor reported 76 % load while the runs were taken. The first
batch of nine pairs came in at medians of 752 (A) and 897 (B) ms; the second batch of six,
taken as the load eased, at medians of 520 (A) and 501 (B). Under that load the absolute
figure cannot be judged against the 100 ms budget — the same launch path measured 77 to
87 ms on this PC a day before, at a lower load. What the runs show is level between the two
builds within the noise: the library read (300 files), the new `Times::read` (one look at
each file's metadata and the log) and the arranged copy land together in the few
milliseconds after the window's loop starts, on the thread the library was always read on.

**Private memory** at 3 s, the library read and listed: 16.6 and 16.7 MiB, +104 KiB for the
library, its order, the times of its 300 notes and the arranged copy — inside the 30 MiB
budget. No idle CPU is added: nothing in the branch runs a timer or a watcher of the library;
the only new thread is the one worker per open that writes the log, and it ends with the
write.

**Not measured**: a keystroke and a scroll frame (the branch adds nothing to the page's paths;
the pane's draw asks the times one hash look-up per note row and one `now` per frame — the
scroll and wheel paths of the Files pane are unchanged); Linux and macOS.
