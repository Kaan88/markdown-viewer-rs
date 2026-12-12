# Startup and memory at toolkit pin `5156cddb`

Measured on Windows on 2026-12-12. A is mdview's `origin/main` at `d31aa84` (toolkit
`2fe67cb`). B is `ca94037` on `feat/pin-05d7f45` (toolkit `5156cddb`). Both were
built with `cargo +1.99.1 build --release --locked -j 8 -p mdview -p mdshared-md-engine --bins`.

Each build opened the same `fixtures/showcase.md` at the default window size. There
were seven runs per build, alternating the order of each pair. The viewers ran on a
separate Windows desktop with `--behind --no-session` and fresh scratch settings and
app-data paths. The first-frame time is from `MDVIEW_TRACE=1`. Private memory is the
viewer's private bytes three seconds after launch.

| Metric | Main median | Branch median | Branch − main | Main range | Branch range |
| --- | ---: | ---: | ---: | ---: | ---: |
| First frame | 80.4 ms | 78.6 ms | −1.8 ms | 74.1–133.4 ms | 70.4–88.5 ms |
| Private memory at 3 s | 25,656 KiB | 25,692 KiB | +36 KiB | 25,580–25,936 KiB | 25,644–26,032 KiB |

The PC was busy. System CPU load ranged from 23.6% to 97.7% over the launch intervals.
Between one and five other Cargo processes were present at launch, with up to one
`rustc` process. The branch's median was within 2 ms of main's, and all seven branch
starts were below 100 ms. Every private memory sample was below 30 MiB.

`mdview.exe` grew from 11,375,616 to 11,419,648 bytes (+43 KiB). Both engine binaries
were 26,349,568 bytes.
