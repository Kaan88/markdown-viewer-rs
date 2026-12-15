# Windows budgets for the release-lock pin

Main was mdview `856e77e` with toolkit `9d016e82`. The branch uses toolkit
`0cb5ec49`. Both builds used Rust 1.99.1 and
`cargo build --release --locked -j 8 -p mdview -p mdshared-md-engine --bins`.

Seven measured pairs alternated launch order after one warm-up per binary. Both
opened `fixtures/showcase.md` in a 1220 × 820 window with `--behind`,
`--no-session` and isolated application data. First frame is from `MDVIEW_TRACE`.
Private memory is from three seconds after launch. Idle CPU is from seconds
three to four. The scroll samples used `--scroll-steps 120` at 150% scale.
Other Rust builds were active on the machine during the samples.

| Metric | Main median | Branch median | Main range | Branch range |
| --- | ---: | ---: | ---: | ---: |
| First frame | 196.7 ms | 203.5 ms | 170.7–334.3 ms | 190.4–248.4 ms |
| Private memory | 24.74 MiB | 24.66 MiB | 24.53–25.36 MiB | 24.58–24.99 MiB |
| Idle process CPU | 0 ms | 0 ms | 0 ms | 0 ms |
| Scroll frame median | 1.22 ms | 1.32 ms | 0.95–1.80 ms | 1.00–1.80 ms |
| Scroll frame p90 | 2.79 ms | 2.91 ms | 1.92–3.72 ms | 2.02–3.42 ms |

Both builds missed the 100 ms startup target on this run. The median paired
startup difference was −2.0 ms. All private memory samples were under 30 MiB.
The scroll harness reports p90 and maximum frame time. It gives no p99.
`mdview.exe` grew from 11,451,904 to 11,607,552 bytes (+152 KiB).
`mdview-engine.exe` was 26,349,568 bytes on both builds.
