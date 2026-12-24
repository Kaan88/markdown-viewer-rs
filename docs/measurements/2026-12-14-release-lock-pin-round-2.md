# Windows startup and idle after serializing library opens

Before is mdview `5874d4e`. Both builds use toolkit `0cb5ec49` and Rust 1.99.1.
Seven measured pairs alternated order after one warm-up per build. Each opened a
copy of `fixtures/showcase.md` listed in its own scratch library. Windows launched
behind with `--no-session` at 1220 × 820. Every run saved the open to the scratch
`opened.ini`.

First frame comes from `MDVIEW_TRACE`. Private memory is from three seconds after
launch, and idle CPU is from seconds three to four.

| Metric | Before median | After median | Before range | After range |
| --- | ---: | ---: | ---: | ---: |
| First frame | 138.1 ms | 141.8 ms | 135.2–175.2 ms | 135.4–148.1 ms |
| Private memory | 23.78 MiB | 23.89 MiB | 23.70–24.15 MiB | 23.80–24.10 MiB |
| Idle process CPU | 0 ms | 0 ms | 0 ms | 0 ms |

Both builds missed the 100 ms startup target. The median paired startup difference
was −0.2 ms. Both stayed below 30 MiB. `mdview.exe` grew by 32 KiB, from
11,607,552 to 11,640,320 bytes.
