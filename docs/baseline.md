# Baseline

**English** · [Русский](baseline.ru.md)

Stage 0 of the specification (docs/tz.md, section 8): the numbers of other terminals on the same Mac, against which
Ferma's non-functional requirements are set. There are three setups:

- `cat` of 1 GB and 10 GB: speed, CPU time and memory, idle and after — [testing.md](testing.md), section 2.2;
- input latency, key press to image — [testing.md](testing.md), section 2.1, the last rows;
- vtebench, how fast a terminal reads escape-heavy output — below.

## vtebench (2026-12-07)

[vtebench](https://github.com/alacritty/vtebench) (commit ead8003) writes the payload of each of its 12 benchmarks to
the terminal again and again, at least 1 MiB per sample, and times how long the terminal takes to read it from the
PTY. Each terminal was started afresh with one window of 960×652 pt at the same place (the setup of section 2.2: its
defaults, a non-blinking cursor), every benchmark ran up to 10 s. The table has the median time of a sample, in ms;
lower is better, the best of each row is in bold.

| Benchmark | Ferma 0.1.3 | Alacritty 0.17.0 | Ghostty 1.4.0 | iTerm2 3.7.9 | Warp 0.2026.12.02 | Terminal (macOS 27.2) |
|---|---|---|---|---|---|---|
| cursor_motion | **4** | 5 | **4** | 121 | 7 | 56 |
| dense_cells | 7 | 7 | **4** | 36 | 7 | 129 |
| light_cells | 6 | 6 | **3** | 21 | 10 | 20 |
| medium_cells | 5 | 6 | **4** | 307 | 10 | 39 |
| scrolling | 40 | 19 | **17** | 22 | 36 | 141 |
| scrolling_bottom_region | 158 | 28 | **12** | 2862 | 23 | 120 |
| scrolling_bottom_small_region | 88 | 39 | **12** | 1760 | 34 | 120 |
| scrolling_fullscreen | **4** | 6 | 6 | 8 | 11 | 22 |
| scrolling_top_region | 157 | 28 | **12** | 2735 | 23 | 10684 |
| scrolling_top_small_region | 91 | 16 | **12** | 1770 | 32 | 119 |
| sync_medium_cells | 5 | 8 | **4** | 323 | 16 | 40 |
| unicode | 6 | 6 | **2** | 107 | 8 | 74 |

The setup is `scripts/bench-terminals/vtebench.py --vtebench <a built clone> ferma ghostty warp terminal` (and
`--iterm-running iterm`); the raw samples go to `target/bench/vtebench/<terminal>.dat`. On macOS the benchmarks as
published read the window size wrongly: `ps -o tty=` pads the terminal's name with spaces, `/dev/ttys017 ` does not
exist, so `cursor_motion` and `light_cells` print nothing (vtebench drops them) and `dense_cells` and the region
setups get no size. The script runs a copy with the name trimmed.

Ferma's column is the release build of 0.1.3 (dffe20d), as in the other setups. Measured again with the last build
(b8dd39d, `scripts/bundle.sh`, release, no debug settings), two runs: every benchmark within 1–3 ms of the column
(`scrolling_fullscreen` 3 ms, regions 86–157 ms); what came since 0.1.3 does not touch reading output.

Scrolling inside a region was made 6–10 times faster end to end (11–20 times in the core) on 2026-12-07 (rows move by
slot number, memory-model.md, 4): with that build all four `scrolling_*_region` benchmarks take 15 ms, ahead of
Alacritty and Warp, 1.25 times Ghostty; the other benchmarks as in the column (testing.md, 2.1). The column keeps
0.1.3 until the next release. Plain scrolling went from 40 to 13 ms the same day (testing.md, 2.1), ahead of Ghostty
and Alacritty.

What a number covers: the time until the terminal has *read* the output. For Ferma that is `fermad` reading and parsing
it into the screen and the history; the window draws separately and may skip frames. Warp's number is its terminal
server's in the same way. Frame rate and latency are not in it.

iTerm2 ran as the owner had it open, with a window of the owner's beside the measured one (`--iterm-running`: the
setup opens a window of its own and closes only that one, it does not quit iTerm2). Alacritty was built from source
(tag v0.17.0, `make app`; the Homebrew cask is disabled since 2026-09-01, its release does not pass Gatekeeper) and
run with `--alacritty-app`.

### What it shows

- **Scrolling inside a region** (`DECSTBM`; how vim, less, tmux and full-screen programs scroll part of the screen):
  Ferma takes 88–158 ms per sample, Ghostty 12, Alacritty 16–39, Warp 23–34, iTerm2 1.7–2.9 s — 7 to 13 times Ghostty,
  2 to 6 times Alacritty. NFR-PERF-2 ("no worse than Alacritty and Ghostty") was not met here with 0.1.3; since 191637f
  the regions take 15 ms (above the table).
- **Whole-screen updates** (`dense_cells`, `light_cells`, `medium_cells`, `unicode`): Ferma takes 1.25–3 times
  Ghostty, on a par with Alacritty, ahead of Warp and Terminal.
- **Plain scrolling**: 40 ms against Ghostty's 17 and Alacritty's 19 with 0.1.3; since 8623009 13 ms (above the
  table). **Cursor motion, full-screen scrolling and synchronized output**: on a par with Ghostty or ahead of it.
- With `cat` of plain text (section 2.2) Ghostty is ahead too: 3.4 s against 4.6 s for 1 GB, at 1.6 times the CPU.

### Not done yet

The thresholds of section 6 of the specification are not refined from these numbers yet.
