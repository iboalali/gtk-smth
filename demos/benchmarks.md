# Benchmarks

The shared-element benchmark script, and what the Pango and tile benchmarks measured.
The variables each demo's benchmark takes are in [testing.md](testing.md).

## The shared-element benchmark

[scripts/bench-all.py](scripts/bench-all.py) runs every shared-element benchmark above in
one go, in interleaved rounds without and with shared elements, and prints one table:
CPU time per frame without, the difference with shared elements per round (min–max and
median), the budget from the [design](../shared-element-design.md#performance-budget-and-benchmark),
the verdict (below) and the frames a second on screen. Above the table it says what drew
the frames: the CPU and power profile, the 1-minute load average at the start and the end
of the run, the GPU the headless GNOME Shell renders on (from its log) and the GSK
renderer and device GTK picked (from `GSK_DEBUG=renderer`), and it flags software
rendering. Started anywhere, it builds the demos and runs itself through `headless.sh`,
so nothing shows on the desktop:

```sh
demos/scripts/bench-all.py                 # every case, GPU and Cairo, 3 rounds of 8 s: ~24 min
demos/scripts/bench-all.py --busy          # the same with a busy loop on every core
demos/scripts/bench-all.py --quick         # 1 round of 4 s: a smoke test (~5 min)
demos/scripts/bench-all.py --cases gallery,mail --renderers gpu --rounds 5
demos/scripts/bench-all.py --wait-idle     # wait (up to 10 min) for the machine to be idle first
demos/scripts/bench-all.py --list          # the cases and the runs behind them
python3 demos/scripts/test_bench_all.py    # unit tests of the verdict and the estimate
```

| Option | What |
|---|---|
| `--rounds N` | interleaved rounds (default 3; the order of the runs flips every round) |
| `--seconds N` | each run's benchmark length (default 8) |
| `--renderers gpu,cairo` | which renderers (default both); `gpu` is GTK's own choice |
| `--gpu-renderer vulkan\|gl` | force a GPU renderer for the `gpu` runs |
| `--cases LIST` | case names or prefixes: `gallery`, `mail`, `long-list`, `columns`, `springs`, `declarative`, … |
| `--busy` | a busy loop on every hardware thread while it measures; killed on any exit (signal handlers, and the kernel kills them if the script dies) |
| `--wait-idle [S]` | before measuring, wait until the 1-minute load average is below one per four hardware threads, for at most S seconds (default 600), then measure anyway |
| `--out DIR` | where `raw.tsv`, every run's output (`runs.log`) and `table.md` go (default `captures/bench/<date>-<time>/`) |
| `--no-build` | skip `cargo build --release -p gtk-smth-demos` |

The cases: the gallery with one and five elements (`SMTH_BENCH`, `SMTH_GALLERY_ELEMENTS`
0/1/5), its details dialog (`SMTH_DIALOG_BENCH`), `mail` (`SMTH_MAIL_SHARED=0` against
the container transform), `long-list` (`SMTH_OPEN=off` against `number` and `row`),
`columns`, `springs` (`SMTH_OPEN_BENCH`, `SMTH_*_SHARED=0`), and `declarative`'s photo,
album and dialog, where "without" is the Rust build and "with" the `.ui` or relm4 build
(budget: nothing more than Rust). A run that gives no numbers is tried three times; the
exit status is 1 if any still didn't. The environment is passed on (GTK's and Mesa's
variables, e.g. `MESA_VK_DEVICE_SELECT=<vendor>:<device>` for another Vulkan device).

The verdict for a case and renderer, with B the budget and one difference per round:

| Verdict | When |
|---|---|
| `within` | every round's difference is at most B |
| `**over**` | every round's difference is above B |
| `noisy` | some rounds above B and some not, and the rounds spread by more than B: max − min of "without", or of the difference. The run can't tell; measure again idle, or with more `--rounds` |
| `within` / `**over**` | some above and some not, the spread at most B: the median against B |

With one round (`--quick`) that round decides. `few frames (n)` in front of the verdict:
a run drew fewer than 30 frames that move (e.g. the gallery dialog with Cairo under load,
8–9 frames in 8 s), so its CPU time per frame isn't reliable. On screen shows `n/a` when a
run presented no two frames in a row: there is no interval to take a rate from. (The rate
isn't frames over the whole run, which would count the pauses between animations.)

Idle or not: an idle run (no `--busy`) that starts with a 1-minute load average above one
per four hardware threads gets a warning on stderr and in the table's header; other
programs then take CPU and the rounds spread more. `--wait-idle` waits for the load to fall
first. The time estimate is the runs times `--seconds` plus 2.2 s each (start, the
1.5 s before measuring, quitting; measured on the ThinkPad: 23–24 min for the full set);
each progress line shows the time left from the measured time a run.

On the development machine (a 2017 quad-core i7 with Intel HD Graphics 630 and an NVIDIA
GTX 1050 Ti) the headless session renders on the Intel GPU: GNOME Shell with GL on
`renderD128` (i915) and GTK with Vulkan on the HD 630, not in software. It reads 3–4 times
the CPU per frame of the ThinkPad because of the machine, so its tables are compared
within themselves. Choosing the NVIDIA GPU for GTK (`MESA_VK_DEVICE_SELECT=10de:1c8c`)
is far slower there (37 ms a frame: every frame crosses to the Intel GPU the shell
composites on), so the default is the right one.

## What the numbers say

Measured with these programs on Ubuntu 26.04 (GTK 4.22, libadwaita 1.9, HarfBuzz 12.3);
details are in [shaping-cache.md](../shaping-cache.md) and the fork's README.

- Re-laying out the card text at a new width: 114–126 µs with Ubuntu's Pango 1.57, 56–58
  µs with upstream `main`, 17–21 µs with the fork; ellipsized after two lines, 96–99,
  86–88 and 22 µs.
- `tiles-prototype` benchmark (34 cards, Exact mode, `GtkLabel`, GPU): 6.5–7.6 ms per frame
  with Pango 1.57, 4.3–4.9 ms with the fork; `FastLabel`, the lower bound for text, 2.9–3.0
  ms.
- With software rendering on half a core, the fork saves about 3 ms of CPU per frame (20.5
  → 17.8 ms). There `FastLabel` doesn't do better, so the rest of the frame is rendering,
  not text.
- That rest, measured (`SMTH_RENDER_PROFILE`): rendering is ~80% of the CPU per frame and
  the cards' blurred shadows ~75% of the rendering. Moving cards drawn from cached images
  take Exact mode from 15.3 to 13.8 ms of CPU per frame and Clip mode from 8.8 to 7.5 ms
  (on screen 32 → 35 and 52 → 55 fps); cards that resize still draw their shadows every
  frame. Details in [findings.md](../findings.md#findings-from-the-software-rendering-split).
