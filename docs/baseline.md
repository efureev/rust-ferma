# Baseline

**English** · [Русский](baseline.ru.md)

Stage 0 of the specification (docs/tz.md, section 8): the numbers of other terminals on the same Mac, against which
Ferma's non-functional requirements are set. There are three setups:

- `cat` of 1 GB and 10 GB: speed, CPU time and memory, idle and after — [testing.md](testing.md), section 2.2;
- input latency, key press to image — [testing.md](testing.md), section 2.1, the last rows;
- vtebench, how fast a terminal reads escape-heavy output — below.

## vtebench (2026-12-07; Ferma 0.1.17, Alacritty and Ghostty again on 2026-12-10)

[vtebench](https://github.com/alacritty/vtebench) (commit ead8003) writes the payload of each of its 12 benchmarks to
the terminal again and again, at least 1 MiB per sample, and times how long the terminal takes to read it from the
PTY. Each terminal was started afresh with one window of 960×652 pt at the same place (the setup of section 2.2: its
defaults, a non-blinking cursor), every benchmark ran up to 10 s. The table has the median time of a sample, in ms;
lower is better, the best of each row among the current versions is in bold.

| Benchmark | Ferma 0.1.17 | Ferma 0.1.4 | Ferma 0.1.3 | Alacritty 0.17.0 | Ghostty 1.4.0 | iTerm2 3.7.9 | Warp 0.2026.12.02 | Terminal (macOS 27.2) |
|---|---|---|---|---|---|---|---|---|
| cursor_motion | **4** | 5 | 4 | **4** | **4** | 121 | 7 | 56 |
| dense_cells | 6 | 6 | 7 | 7 | **3** | 36 | 7 | 129 |
| light_cells | 6 | 6 | 6 | 6 | **2** | 21 | 10 | 20 |
| medium_cells | **4** | 4 | 5 | 6 | **4** | 307 | 10 | 39 |
| scrolling | **13** | 13 | 40 | 18 | 16 | 22 | 36 | 141 |
| scrolling_bottom_region | **11** | 12 | 158 | 28 | 12 | 2862 | 23 | 120 |
| scrolling_bottom_small_region | **12** | 13 | 88 | 39 | **12** | 1760 | 34 | 120 |
| scrolling_fullscreen | **3** | 4 | 4 | 6 | 6 | 8 | 11 | 22 |
| scrolling_top_region | **11** | 12 | 157 | 27 | 12 | 2735 | 23 | 10684 |
| scrolling_top_small_region | **12** | 13 | 91 | 16 | **12** | 1770 | 32 | 119 |
| sync_medium_cells | **4** | 4 | 5 | 8 | **4** | 323 | 16 | 40 |
| unicode | 6 | 6 | 6 | 6 | **2** | 107 | 8 | 74 |

The setup is `scripts/bench-terminals/vtebench.py --vtebench <a built clone> ferma ghostty warp terminal` (and
`--iterm-running iterm`); the raw samples go to `target/bench/vtebench/<terminal>.dat`. On macOS the benchmarks as
published read the window size wrongly: `ps -o tty=` pads the terminal's name with spaces, `/dev/ttys017 ` does not
exist, so `cursor_motion` and `light_cells` print nothing (vtebench drops them) and `dense_cells` and the region
setups get no size. The script runs a copy with the name trimmed.

Ferma 0.1.4 is its release build, two runs with the same numbers; the column of 0.1.3 (dffe20d) is kept beside it.
Between them: scrolling inside a region moves rows by slot number instead of copying them (memory-model.md, 4), a
short line costs what its text costs, and the tables hash with a faster keyed hash (testing.md, 2.1).

Ferma 0.1.17 (the release build, 58bdeb6), Alacritty and Ghostty were run again on 2026-12-10, the setup run from
iTerm2; the other columns are from 2026-12-07. 0.1.17 reads as 0.1.4 within a millisecond on every row, a little
faster inside scrolling regions (11–12 ms against 12–13).

What a number covers: the time until the terminal has *read* the output. For Ferma that is `fermad` reading and parsing
it into the screen and the history; the window draws separately and may skip frames. Warp's number is its terminal
server's in the same way. Frame rate and latency are not in it.

iTerm2 ran as the owner had it open, with a window of the owner's beside the measured one (`--iterm-running`: the
setup opens a window of its own and closes only that one, it does not quit iTerm2). Alacritty was built from source
(tag v0.17.0, `make app`; the Homebrew cask is disabled since 2026-09-01, its release does not pass Gatekeeper) and
run with `--alacritty-app`.

### What it shows

- **Scrolling inside a region** (`DECSTBM`; how vim, less, tmux and full-screen programs scroll part of the screen):
  Ferma 0.1.17 takes 11–12 ms per sample, as Ghostty (12), ahead of Alacritty (16–39), Warp (23–34) and iTerm2
  (1.7–2.9 s). 0.1.3 took 88–158 ms.
- **Plain scrolling**: 13 ms, ahead of Ghostty (16) and Alacritty (18); 0.1.3 took 40.
- **Whole-screen updates** (`dense_cells`, `light_cells`, `medium_cells`, `unicode`): Ferma takes 4–6 ms, as
  Ghostty on `medium_cells` and 2–3 times Ghostty on the rest (`unicode` the furthest), on a par with Alacritty or
  ahead of it, ahead of Warp and Terminal.
- **Cursor motion, full-screen scrolling and synchronized output**: on a par with Ghostty or ahead of it.
- With `cat` of plain text (section 2.2) Ghostty is ahead: 3.0 s against 3.8 s for 1 GB, at 1.7 times the CPU.

### Not done yet

The thresholds of section 6 of the specification are not refined from these numbers yet.
