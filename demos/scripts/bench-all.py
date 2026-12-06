#!/usr/bin/env python3
# The whole shared-element benchmark set in one command: every case measured so far
# (the gallery with one and five elements, its details dialog, mail, long-list's row
# number and row as a container, columns, springs, and the declarative demo's three
# builds), each with the GPU renderer and with Cairo, in interleaved rounds without and
# with shared elements. Prints one table (without, with, the difference per round, the
# verdict against the budget in shared-element-design.md, and the frames a second on
# screen) and which renderer and GPU driver drew it.
#
#   demos/scripts/bench-all.py [options]
#
#   demos/scripts/bench-all.py                    # everything, idle: about 25 minutes
#   demos/scripts/bench-all.py --busy             # the same with every core busy
#   demos/scripts/bench-all.py --quick            # one round of 4 s: a smoke test
#   demos/scripts/bench-all.py --cases gallery,mail --renderers gpu
#   demos/scripts/bench-all.py --list             # the cases and what they run
#
# Options:
#   --rounds N        interleaved rounds (default 3)
#   --seconds N       length of each run's benchmark (default 8)
#   --renderers LIST  gpu, cairo or both (default gpu,cairo); gpu is GTK's own choice
#                     unless --gpu-renderer names one (vulkan, gl)
#   --cases LIST      case names or their prefixes (gallery, long-list, declarative, …)
#   --busy            a busy loop on every core while it measures (killed on any exit)
#   --quick           --rounds 1 --seconds 4
#   --out DIR         where the raw numbers, each run's output and the table go
#                     (default captures/bench/<date>-<time>, ignored by git)
#   --no-build        don't run `cargo build --release -p gtk-smth-demos` first
#
# It runs in a headless GNOME Shell of its own (demos/scripts/headless.sh), like every
# benchmark here: started anywhere else, it builds the demos and runs itself again
# through the wrapper. Nothing shows on the desktop and no setting is written. The
# environment is passed on, so GTK's and Mesa's variables work as usual (e.g.
# MESA_VK_DEVICE_SELECT=<vendor:device> for another Vulkan device).
#
# CPU time per frame is the demos' own meter (the GTK thread, the frames that move);
# "with" is the difference to "without" in the same round, so the spread between rounds
# doesn't hide in it. Exit status: 0 when every run gave numbers, 1 otherwise.
import argparse, atexit, ctypes, datetime, os, re, shutil, signal, statistics
import subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HEADLESS = os.path.join(ROOT, 'demos', 'scripts', 'headless.sh')
BIN = os.path.join(ROOT, 'target', 'release')

# A run: the demo, the variable that starts its benchmark, and its settings.
RUNS = {
    'gallery-0': ('gallery', 'SMTH_BENCH', {'SMTH_GALLERY_ELEMENTS': '0'}),
    'gallery-1': ('gallery', 'SMTH_BENCH', {'SMTH_GALLERY_ELEMENTS': '1'}),
    'gallery-5': ('gallery', 'SMTH_BENCH', {'SMTH_GALLERY_ELEMENTS': '5'}),
    'dialog-0': ('gallery', 'SMTH_DIALOG_BENCH', {'SMTH_GALLERY_ELEMENTS': '0'}),
    'dialog-1': ('gallery', 'SMTH_DIALOG_BENCH', {}),
    'mail-0': ('mail', 'SMTH_BENCH', {'SMTH_MAIL_SHARED': '0'}),
    'mail-1': ('mail', 'SMTH_BENCH', {}),
    'list-off': ('long-list', 'SMTH_OPEN_BENCH', {'SMTH_OPEN': 'off'}),
    'list-number': ('long-list', 'SMTH_OPEN_BENCH', {'SMTH_OPEN': 'number'}),
    'list-row': ('long-list', 'SMTH_OPEN_BENCH', {'SMTH_OPEN': 'row'}),
    'columns-0': ('columns', 'SMTH_OPEN_BENCH', {'SMTH_COLUMNS_SHARED': '0'}),
    'columns-1': ('columns', 'SMTH_OPEN_BENCH', {}),
    'springs-0': ('springs', 'SMTH_OPEN_BENCH', {'SMTH_SPRINGS_SHARED': '0'}),
    'springs-1': ('springs', 'SMTH_OPEN_BENCH', {}),
}
for build in ('rust', 'ui', 'relm4'):
    for what in ('photo', 'album', 'dialog'):
        RUNS[f'decl-{build}-{what}'] = (
            'declarative', 'SMTH_BENCH', {'SMTH_BUILD': build, 'SMTH_BENCH_CASE': what})

# A case: its name, what the table calls it, the run without and the run with shared
# elements, and the budget for the difference (ms of CPU a frame). The declarative
# demo has shared elements in every build: its "without" is the Rust build, and a
# .ui or relm4 build is meant to cost nothing more.
CASES = [
    ('gallery-1', 'Gallery, one element', 'gallery-0', 'gallery-1', 0.3),
    ('gallery-5', 'Gallery, five elements', 'gallery-0', 'gallery-5', 1.0),
    ('gallery-dialog', 'Gallery dialog', 'dialog-0', 'dialog-1', 0.3),
    ('mail', 'mail, the message as a container', 'mail-0', 'mail-1', 0.3),
    ('long-list-number', "long-list, a row's number", 'list-off', 'list-number', 0.3),
    ('long-list-row', 'long-list, the row as a container', 'list-off', 'list-row', 0.3),
    ('columns', 'columns, a cell', 'columns-0', 'columns-1', 0.3),
    ('springs', 'springs, a box into its page', 'springs-0', 'springs-1', 0.3),
]
for what, title in (('photo', 'a photo'), ('album', 'an album'), ('dialog', 'the dialog')):
    for build, name in (('ui', '.ui'), ('relm4', 'relm4')):
        CASES.append((f'declarative-{what}-{build}', f'declarative, {title}: {name} − Rust',
                      f'decl-rust-{what}', f'decl-{build}-{what}', 0.3))


def parse_args():
    p = argparse.ArgumentParser(description='The shared-element benchmark set.')
    p.add_argument('--rounds', type=int, default=3)
    p.add_argument('--seconds', type=int, default=8)
    p.add_argument('--renderers', default='gpu,cairo')
    p.add_argument('--gpu-renderer', default=None)
    p.add_argument('--cases', default=None)
    p.add_argument('--busy', action='store_true')
    p.add_argument('--quick', action='store_true')
    p.add_argument('--out', default=None)
    p.add_argument('--no-build', action='store_true')
    p.add_argument('--list', action='store_true')
    a = p.parse_args()
    if a.quick:
        a.rounds, a.seconds = 1, 4
    a.renderers = [r.strip() for r in a.renderers.split(',') if r.strip()]
    for r in a.renderers:
        if r not in ('gpu', 'cairo'):
            p.error(f'unknown renderer {r!r} (gpu or cairo)')
    cases = CASES
    if a.cases:
        wanted = [c.strip() for c in a.cases.split(',') if c.strip()]
        cases = [c for c in CASES if any(c[0] == w or c[0].startswith(w + '-') or
                                         c[0].startswith(w) for w in wanted)]
        if not cases:
            p.error('no case matches ' + a.cases + ' (see --list)')
    a.case_list = cases
    return a


def in_test_session():
    s = os.environ.get('SMTH_TEST_SESSION')
    return bool(s) and os.environ.get('WAYLAND_DISPLAY') == s


def build():
    cargo = shutil.which('cargo') or os.path.expanduser('~/.cargo/bin/cargo')
    print('building the demos (cargo build --release -p gtk-smth-demos)…', flush=True)
    r = subprocess.run([cargo, 'build', '--release', '-p', 'gtk-smth-demos'], cwd=ROOT)
    if r.returncode != 0:
        sys.exit('bench-all.py: the build failed')


# --- every core busy: a load generator that can't outlive this script ---------------

loads = []


def stop_loads():
    for p in loads:
        try:
            p.kill()
        except ProcessLookupError:
            pass
    for p in loads:
        try:
            p.wait(timeout=5)
        except Exception:
            pass
    loads.clear()


def die_with_parent():
    # PR_SET_PDEATHSIG: the loop gets SIGKILL when this script goes, however it goes.
    try:
        ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGKILL)
    except Exception:
        pass


def start_loads():
    n = os.cpu_count() or 1
    for _ in range(n):
        loads.append(subprocess.Popen(['sh', '-c', 'while :; do :; done'],
                                      preexec_fn=die_with_parent))
    return n


def on_signal(signum, _frame):
    stop_loads()
    sys.exit(128 + signum)


# --- what draws -----------------------------------------------------------------------

def driver_of(node):
    try:
        return os.path.basename(os.readlink(f'/sys/class/drm/{os.path.basename(node)}/device/driver'))
    except OSError:
        return '?'


SOFTWARE = re.compile(r'llvmpipe|lavapipe|softpipe|swrast|software', re.I)


def renderer_info(gpu_renderer):
    """Which GSK renderer and which device a GPU run gets, from GTK's own debug output."""
    env = dict(os.environ, GSK_DEBUG='renderer', GDK_DEBUG='vulkan,opengl', SMTH_BENCH='1')
    env.pop('GSK_RENDERER', None)
    if gpu_renderer:
        env['GSK_RENDERER'] = gpu_renderer
    try:
        out = subprocess.run([os.path.join(BIN, 'mail')], env=env, capture_output=True,
                             text=True, errors='replace', timeout=120)
        text = out.stdout + out.stderr
    except subprocess.TimeoutExpired:
        return 'unknown (the probe timed out)', False
    m = re.findall(r"Using renderer '(\w+)'", text)
    renderer = m[-1] if m else 'unknown'
    device, software = '', False
    if 'Vulkan' in renderer:
        names = dict(re.findall(r'Vulkan Device (\d+):\s*\n\s*(.+)', text))
        used = re.search(r'Using Vulkan device (\d+)', text)
        if used:
            device = names.get(used.group(1), 'device ' + used.group(1)).strip()
    elif 'GL' in renderer:
        node = re.search(r' - Device: (\S+)', text)
        vendor = re.search(r' - Vendor: (.+)', text)
        device = (f'{node.group(1)} ({driver_of(node.group(1))})' if node else
                  'no render node (software?)')
        if vendor:
            device += ', EGL ' + vendor.group(1).strip()
        if not node:
            software = True
    elif 'Cairo' in renderer:
        software = True
    if device and SOFTWARE.search(device):
        software = True
    return renderer + (f' on {device}' if device else ''), software


def compositor_info():
    """Where the headless GNOME Shell renders, from its log (headless.sh keeps it)."""
    log = os.path.join(os.environ.get('SMTH_HEADLESS_TMP', ''), 'shell.log')
    try:
        text = open(log, errors='replace').read()
    except OSError:
        return 'unknown (no shell log)', False
    m = re.search(r'GPU (/dev/dri/\S+) selected as primary', text)
    if m:
        return f'{m.group(1)} ({driver_of(m.group(1))})', False
    m = re.findall(r"Created gbm renderer for '([^']+)'", text)
    if m:
        return ', '.join(f'{n} ({driver_of(n)})' for n in m), False
    if re.search(r'surfaceless|llvmpipe|software', text, re.I):
        return 'software rendering (no GPU found)', True
    return 'unknown', False


def first_line(cmd):
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=10)
        return r.stdout.strip().splitlines()[0] if r.returncode == 0 and r.stdout.strip() else ''
    except Exception:
        return ''


def machine_info():
    cpu = ''
    try:
        for line in open('/proc/cpuinfo'):
            if line.startswith('model name'):
                cpu = line.split(':', 1)[1].strip()
                break
    except OSError:
        pass
    gov = ''
    try:
        gov = open('/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor').read().strip()
    except OSError:
        pass
    profile = first_line(['powerprofilesctl', 'get']) if shutil.which('powerprofilesctl') else ''
    gtk = first_line(['pkg-config', '--modversion', 'gtk4'])
    adw = first_line(['pkg-config', '--modversion', 'libadwaita-1'])
    head = first_line(['git', '-C', ROOT, 'describe', '--always', '--dirty'])
    return {
        'cpu': f'{cpu}, {os.cpu_count()} threads' + (f', governor {gov}' if gov else '') +
               (f', power profile {profile}' if profile else ''),
        'libs': ', '.join(x for x in (f'GTK {gtk}' if gtk else '', f'libadwaita {adw}' if adw else '') if x),
        'head': head,
        'kernel': os.uname().release,
    }


# --- runs -----------------------------------------------------------------------------

CPU = re.compile(r'cpu ([\d.]+) ms/frame')
FPS = re.compile(r'([\d.]+) fps on screen')


def run_once(name, renderer, args, log):
    demo, var, extra = RUNS[name]
    env = dict(os.environ, **extra)
    env[var] = str(args.seconds)
    env.pop('GSK_RENDERER', None)
    if renderer == 'cairo':
        env['GSK_RENDERER'] = 'cairo'
    elif args.gpu_renderer:
        env['GSK_RENDERER'] = args.gpu_renderer
    for attempt in range(3):
        try:
            r = subprocess.run([os.path.join(BIN, demo)], env=env, capture_output=True,
                               text=True, errors='replace', timeout=args.seconds * 4 + 90)
            out, status = r.stdout + r.stderr, r.returncode
        except subprocess.TimeoutExpired as e:
            out, status = str(e.stdout or '') + '\n(timed out)', -1
        log.write(f'### {name} {renderer} (attempt {attempt + 1}, exit {status})\n{out}\n')
        log.flush()
        cpu, fps = CPU.search(out), FPS.search(out)
        if status == 0 and cpu:
            return float(cpu.group(1)), (float(fps.group(1)) if fps else None)
        print(f'  {name} ({renderer}) gave no numbers (exit {status}), again', flush=True)
    return None, None


def fmt_range(xs, signed=False):
    lo, hi = min(xs), max(xs)

    def f(x):
        s = f'{x:+.2f}' if signed else f'{x:.2f}'
        return s.replace('-', '−')
    return f(lo) if abs(hi - lo) < 0.005 else f'{f(lo)}–{f(hi)}'


def verdict(diffs, budget):
    over = sum(1 for d in diffs if d > budget)
    if over == 0:
        return 'within'
    if over == len(diffs):
        return '**over**'
    return f'over in {over} of {len(diffs)}'


def main():
    args = parse_args()
    if args.list:
        for cid, title, wo, w, budget in CASES:
            print(f'{cid:28} {title}  [{wo} → {w}, budget {budget} ms]')
            for run in (wo, w):
                demo, var, extra = RUNS[run]
                print(f'{"":30}{run}: {" ".join(f"{k}={v}" for k, v in extra.items())} '
                      f'{var}=<s> target/release/{demo}')
        return 0
    if not in_test_session():
        if not args.no_build:
            build()
        # The benchmarks run in a headless shell of their own, never on the desktop.
        os.execv(HEADLESS, [HEADLESS, sys.executable, os.path.abspath(__file__)] +
                 [a for a in sys.argv[1:] if a != '--no-build'] + ['--no-build'])

    for s in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, on_signal)
    atexit.register(stop_loads)

    out_dir = args.out or os.path.join(
        ROOT, 'captures', 'bench', datetime.datetime.now().strftime('%Y-%m-%d-%H%M%S'))
    os.makedirs(out_dir, exist_ok=True)
    log = open(os.path.join(out_dir, 'runs.log'), 'w')
    raw = open(os.path.join(out_dir, 'raw.tsv'), 'w')
    raw.write('round\trenderer\trun\tcpu_ms_per_frame\tfps_on_screen\n')

    info = machine_info()
    shell, shell_soft = compositor_info()
    renderers = {}
    if 'gpu' in args.renderers:
        renderers['gpu'] = renderer_info(args.gpu_renderer)
    if 'cairo' in args.renderers:
        renderers['cairo'] = ('GskCairoRenderer (software)', True)

    runs = []
    for _, _, wo, w, _ in args.case_list:
        for r in (wo, w):
            if r not in runs:
                runs.append(r)
    total = len(runs) * len(args.renderers) * args.rounds
    print(f'{len(args.case_list)} cases, {len(runs)} runs × {len(args.renderers)} renderers × '
          f'{args.rounds} rounds of {args.seconds} s = {total} runs'
          f' (about {total * (args.seconds + 3) // 60 + 1} min)', flush=True)

    busy = ''
    if args.busy:
        n = start_loads()
        busy = f'every core busy ({n} busy loops)'
        print(busy, flush=True)
        time.sleep(1)

    results = {}  # (renderer, run) -> [(cpu, fps) per round]
    failed = []
    started = time.monotonic()
    done = 0
    try:
        for rnd in range(args.rounds):
            order = runs if rnd % 2 == 0 else list(reversed(runs))
            for renderer in args.renderers:
                for run in order:
                    done += 1
                    cpu, fps = run_once(run, renderer, args, log)
                    print(f'[{done}/{total}] round {rnd + 1} {renderer:5} {run:18} '
                          + (f'{cpu:6.2f} ms/frame  {fps or 0:5.1f} fps on screen'
                             if cpu is not None else 'FAILED'), flush=True)
                    raw.write(f'{rnd + 1}\t{renderer}\t{run}\t{cpu if cpu is not None else ""}\t'
                              f'{fps if fps is not None else ""}\n')
                    raw.flush()
                    results.setdefault((renderer, run), []).append((rnd, cpu, fps))
                    if cpu is None:
                        failed.append(f'{run} ({renderer}, round {rnd + 1})')
    finally:
        stop_loads()
    minutes = (time.monotonic() - started) / 60

    lines = []
    lines.append(f'Shared-element benchmark, {datetime.date.today()} at {info["head"]}: '
                 f'{args.rounds} interleaved round(s) of {args.seconds} s, '
                 + (busy if busy else 'idle') + f', {minutes:.0f} min.')
    lines.append('')
    lines.append(f'- Machine: {info["cpu"]}; kernel {info["kernel"]}; {info["libs"]}')
    lines.append('- Headless GNOME Shell renders on: ' + shell +
                 (' — **software**' if shell_soft else ''))
    for r, (desc, soft) in renderers.items():
        lines.append(f'- {r.upper() if r == "gpu" else "Cairo"} runs: {desc}' +
                     (' — **software rendering**' if soft and r == 'gpu' else ''))
    lines.append('')
    lines.append('CPU time per frame of the frames that move (the GTK thread); "with" is the '
                 'difference to "without" in the same round (min–max over the rounds, median); '
                 'on screen: frames presented a second, median, without → with.')
    lines.append('')
    lines.append('| Case | Renderer | Without | With (difference) | Budget | Verdict | On screen |')
    lines.append('|---|---|---|---|---|---|---|')
    for cid, title, wo, w, budget in args.case_list:
        for renderer in args.renderers:
            a = {rnd: (c, f) for rnd, c, f in results.get((renderer, wo), []) if c is not None}
            b = {rnd: (c, f) for rnd, c, f in results.get((renderer, w), []) if c is not None}
            rounds = sorted(set(a) & set(b))
            name = 'GPU' if renderer == 'gpu' else 'Cairo'
            if not rounds:
                lines.append(f'| {title} | {name} | — | — | {budget} | no numbers | — |')
                continue
            without = [a[r][0] for r in rounds]
            diffs = [b[r][0] - a[r][0] for r in rounds]
            med = statistics.median(diffs)
            fa = [a[r][1] for r in rounds if a[r][1] is not None]
            fb = [b[r][1] for r in rounds if b[r][1] is not None]
            screen = '—'
            if fa and fb:
                ma, mb = statistics.median(fa), statistics.median(fb)
                screen = f'{ma:.1f} → {mb:.1f}' + (' (fewer)' if mb < ma - 3 else '')
            lines.append(f'| {title} | {name} | {fmt_range(without)} ms | '
                         f'{fmt_range(diffs, True)} ({fmt_range([med], True)}) | {budget} | '
                         f'{verdict(diffs, budget)} | {screen} |')
    if failed:
        lines.append('')
        lines.append('Runs that gave no numbers (three tries each): ' + ', '.join(failed))
    if any(soft for r, (_, soft) in renderers.items() if r == 'gpu') or shell_soft:
        lines.append('')
        lines.append('Note: software rendering in the GPU runs or in the shell; CPU times are '
                     'not comparable with a machine that renders on a GPU.')
    table = '\n'.join(lines)
    print()
    print(table)
    with open(os.path.join(out_dir, 'table.md'), 'w') as f:
        f.write(table + '\n')
    print(f'\n(raw numbers, every run\'s output and this table: {out_dir})')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
