# Windows startup and idle with the history drain

Before is mdview `9a20bf9`. Both builds use toolkit `0cb5ec49` and Rust 1.99.1.
Seven measured pairs alternated order after one warm-up per build. Each opened a
copy of `fixtures/showcase.md` listed in its own scratch library. Windows launched
behind with `--no-session` at 1220 × 820. Every run wrote the open to the scratch
`opened.ini`.

First frame comes from `MDVIEW_TRACE`. Private memory is from three seconds after
launch, and idle CPU is from seconds three to four.

| Metric | Before median | After median | Before range | After range |
| --- | ---: | ---: | ---: | ---: |
| First frame | 76.2 ms | 86.7 ms | 74.8–96.2 ms | 72.2–110.7 ms |
| Private memory | 25,868 KiB | 26,064 KiB | 25,708–26,160 KiB | 25,680–26,240 KiB |
| Idle process CPU | 0 ms | 0 ms | 0 ms | 0 ms |

The median paired startup difference was +11.0 ms. Both medians met the 100 ms
target. Two runs after the change exceeded it. All private memory samples stayed
below 30 MiB.
