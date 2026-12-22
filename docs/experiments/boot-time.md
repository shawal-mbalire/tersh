# Boot time experiments (2026-12-22)

Goal: a much faster launch (ideally 10x, about 66 ms) with no background process.

## Result so far

Fixing the first paint takes the time until the window shows from about 660 ms to
490 ms (26% less). Nothing tried gets close to 10x.

**Correction:** every row below up to the `/bin/sh` one was measured with bash,
because tersh took `$SHELL` from the session that ran the benchmark. tersh now
always starts the account's login shell (`nu` on this machine). Measured that way:

| Variant (login shell, nu) | Total (ms) |
| ------------------------- | ---------: |
| Final build               |        477 |
| Final build + DMA-BUF off |        390 |

The shell's share is about 110 ms (session started to first paint). On its own,
`just headless` gets first output from nu in about 120 ms and from bash in about
150 ms.

## Method

- Fedora 44, Hyprland (Wayland), WebKitGTK 2.54.3.
- Ten visible launches per variant, variants interleaved, after one warm-up round.
  Figures are medians. These are warm starts: a cold start after login was not measured.
- "Total" is from starting the process to the host logging `showing the window`.
  It does not include the compositor's own open animation or presenting the frame.
- Release builds made in the `tersh-dev` toolbox and run on the host, except
  `appimage`, which is the installed 0.6.4.
- Stage times come from `RUST_LOG=info`. Page stages are stamped when the host
  receives them, so they include a little IPC delay.

## Experiments

| Variant                              | Total (ms) | Window content when shown | Verdict                        |
| ------------------------------------ | ---------: | ------------------------- | ------------------------------ |
| Installed AppImage 0.6.4             |        704 | prompt after it shows     | reference                      |
| Native build                         |        678 | prompt after it shows     | AppImage costs little          |
| `WEBKIT_DISABLE_COMPOSITING_MODE=1`  |        659 | prompt after it shows     | within noise                   |
| `GDK_BACKEND=x11`                    |        684 | prompt after it shows     | no gain                        |
| `WEBKIT_DISABLE_DMABUF_RENDERER=1`   |        568 | prompt after it shows     | saves about 110 ms             |
| Paint the first frame from a timer   |        476 | prompt                    | **kept**                       |
| Show as soon as the session exists   |        355 | blank for about 50 ms     | not kept                       |
| Timer paint + DMA-BUF off            |        421 | prompt                    | optional                       |
| Show early + DMA-BUF off             |        300 | blank for about 80 ms     | not kept                       |
| Final build (timer paint, animation) |        490 | prompt                    | current                        |
| Final build + DMA-BUF off            |        415 | prompt                    | optional                       |
| Final build, `SHELL=/bin/sh`         |        364 | prompt                    | shows the cost of bash startup |

Absolute figures drift by some tens of milliseconds between sessions, so compare
rows measured together.

## Why the first paint was slow

The window starts hidden, and WebKit runs no animation frames while it is hidden.
The first paint waited on one, so the window was only shown when the 300 ms
fallback (`READY_FALLBACK_MS`) fired. The first frame is now painted from a timer.

## Time budget (final build, measured with bash; nu is within 20 ms)

| Stage                        | At (ms) | Took (ms) |
| ---------------------------- | ------: | --------: |
| Process start to `main`      |      69 |        69 |
| GTK and app setup            |     124 |        55 |
| Window and WebView creation  |     191 |        67 |
| Web process up, page load    |     315 |       124 |
| Page script start            |     338 |        23 |
| Settings fetched and applied |     351 |        13 |
| Session started              |     364 |        13 |
| Shell prompt to first paint  |     490 |       126 |

"At" counts from process start; the stage marks count from `main`. Fonts finish
loading about 40 ms after the session starts, in parallel, and do not hold up the
window.

## What is left to gain

1. **Shell startup, about 110 ms.** This is the login shell reading its startup
   files, not tersh. Trimming those files is the way to shrink it.
2. **DMA-BUF renderer off, about 75 to 110 ms.** It shortens the web process
   start. Its effect on scrolling and rendering speed was **not** measured, so
   measure that before making it the default.
3. **WebKitGTK and GTK, about 250 ms** (app setup, WebView, page load). Only a
   different renderer removes this.

A 10x gain (66 ms) is not reachable this way: process start alone already takes
about that long.

## Animations

- Opening: a 120 ms fade and scale of the page, started as the window is shown.
  Nothing waits for it.
- Closing: the same in reverse, while the session hangs up on another thread. The
  app exits when both are done, waiting at most 1 s for the session.
- Measured: a close request exits in about 170 ms, and `exit` in the shell takes
  the same 120 ms close path. No processes were left behind.
- **Not checked:** how either animation looks. Hyprland also animates window
  open and close (`popin 87%`), so the two play on top of each other.
- A second close request while closing skips the animation.
- A restart after an update does not animate.

## Reproducing

```bash
RUST_LOG=info tersh        # prints `boot <stage> <ms>` lines
just headless --type 'echo hi\n' --expect hi   # no window; for development, not profiling
```
