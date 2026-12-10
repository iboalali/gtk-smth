#!/usr/bin/env python3
# Drives the `board` demo with a real (simulated) pointer and keyboard: a headless GNOME
# Shell's remote desktop (org.gnome.Mutter.RemoteDesktop), so GTK sees a real gdk::Drag.
# Run it inside the headless session (see demos/testing.md):
#   drive-board.py target/release/board <capture dir> [a11y]
# It drags a card into another column, cancels one with Escape, drops one on the header
# bar and one outside the window, holds one over the backlog (its rows part, the gap
# follows the pointer and closes when it leaves) and drops it there, printing the board's `probe:` events and a check per
# drag (it started, and ended as it should), then `checks: N ok, M failed` (exit status 1
# if one failed); with `a11y` it holds a drag over a column and prints that column's
# AT-SPI children (names and positions) before, while the drop's stand-in holds the gap,
# and after the drop, then the same over the backlog's list view. It runs on Wayland and on
# X11 (Xwayland, `GDK_BACKEND=x11`: `headless.sh -x`).
#
# It moves like a hand: keys are held for a moment, and the pointer keeps moving a little
# before it lets go. On X11 GDK's drag looks for the window under the pointer only when
# the pointer moves, so a drag that begins on the last motion and is let go without
# another one is a cancel (`NoTarget`) wherever it is; and mutter loses the release of a
# key let go within a few ms of the press that ends an X11 drag, so Xwayland repeats that
# key (Escape) until the next key event.
import subprocess, sys, threading, time, os
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

# This moves the pointer of the session it runs in, so it runs in the test session only
# (demos/scripts/headless.sh sets SMTH_TEST_SESSION to its own Wayland display), never on
# the desktop.
session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('drive-board.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/drive-board.py ...')

board_bin, capture = sys.argv[1], sys.argv[2]
env = dict(os.environ, SMTH_BOARD_PROBE='1', SMTH_CAPTURE=capture)
proc = subprocess.Popen([board_bin], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
lines, cards, state = [], {}, {'pointer': None, 'calm': False, 'backlog': None, 'gap': None}
lock = threading.Lock()
def reader():
    pending = {}
    for line in proc.stdout:
        line = line.rstrip('\n')
        if not line.startswith('probe: '):
            continue
        msg = line[7:]
        with lock:
            if msg.startswith('card '):
                p = msg.split(' ', 7)
                pending[(int(p[1]), int(p[2]))] = (float(p[3]), float(p[4]), float(p[5]), float(p[6]), p[7])
            elif msg.startswith('window '):
                pending = {}
                state['calm'] = msg.endswith('true')
            elif msg.startswith('backlog '):
                p = msg.split()
                state['backlog'] = tuple(float(v) for v in p[1:5])
                state['gap'] = None if p[6] == '-' else int(p[6])
            elif msg == 'geometry end':
                cards.clear(); cards.update(pending)
            elif msg.startswith('pointer ') or msg.startswith('drag-pointer '):
                p = msg.split(); state['pointer'] = (float(p[1]), float(p[2]))
            else:
                lines.append(msg); print('  event:', msg, flush=True)
threading.Thread(target=reader, daemon=True).start()

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def rd(path, method, args=None, sig=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path, 'org.gnome.Mutter.RemoteDesktop' + ('' if path.endswith('RemoteDesktop') else '.Session'),
                         method, args, sig and GLib.VariantType(sig), 0, 5000, None)
sp = rd('/org/gnome/Mutter/RemoteDesktop', 'CreateSession', None, '(o)').unpack()[0]
rd(sp, 'Start')
cur = [0.0, 0.0]
def rel(dx, dy):
    rd(sp, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
    cur[0] += dx; cur[1] += dy
def button(down):
    rd(sp, 'NotifyPointerButton', GLib.Variant('(ib)', (272, down)))
def key(sym, down):
    rd(sp, 'NotifyKeyboardKeysym', GLib.Variant('(ub)', (sym, down)))
def tap(sym):
    key(sym, True); time.sleep(0.06); key(sym, False)
def wait(cond, what, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        with lock:
            if cond(): return True
        time.sleep(0.05)
    print('  TIMEOUT waiting for', what, flush=True); return False

wait(lambda: state['calm'] and cards, 'the board')
time.sleep(0.5)
# The first key the remote desktop sends to an Xwayland client is lost: one that does
# nothing (Shift) goes first.
tap(0xffe1)
rel(-5000, -5000); cur[:] = [0, 0]
time.sleep(0.2)
rel(640, 400); time.sleep(0.3)
wait(lambda: state['pointer'] is not None, 'a pointer report')
off = (640 - state['pointer'][0], 400 - state['pointer'][1])
print('window offset on screen', off, flush=True)
def to_screen(p): return (p[0] + off[0], p[1] + off[1])
def glide(target, steps=20, dt=0.016):
    sx, sy = cur
    for k in range(1, steps + 1):
        tx = sx + (target[0] - sx) * k / steps; ty = sy + (target[1] - sy) * k / steps
        rel(tx - cur[0], ty - cur[1]); time.sleep(dt)
def linger():
    # A hand on the mouse doesn't stop dead: a few small moves, back where it was.
    for d in (1, -1, 1, -1):
        rel(d, 0); time.sleep(0.03)
def centre(k, n):
    x, y, w, h, t = cards[(k, n)]; return (x + w / 2, y + h / 3), t

def atspi_snapshot(label):
    gi.require_version('Atspi', '2.0')
    from gi.repository import Atspi
    desktop = Atspi.get_desktop(0)
    apps = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
    app = next((a for a in apps if a and a.get_name() in ('board', 'Board')), None)
    if app is None:
        print('  atspi: no app', [a.get_name() for a in apps if a], flush=True); return
    out = []
    def walk(node, depth):
        try:
            role = node.get_role_name()
        except Exception:
            return
        if role in ('list',):
            items = []
            for i in range(node.get_child_count()):
                c = node.get_child_at_index(i)
                attrs = c.get_attributes() or {}
                name = c.get_name()
                if not name:
                    def first_label(n):
                        for j in range(n.get_child_count()):
                            k = n.get_child_at_index(j)
                            if k.get_role_name() == 'label' and k.get_name(): return k.get_name()
                            r = first_label(k)
                            if r: return r
                    name = first_label(c)
                items.append(f"{name} {attrs.get('posinset', '?')}/{attrs.get('setsize', '?')}")
            out.append(items)
            return
        for i in range(node.get_child_count()):
            walk(node.get_child_at_index(i), depth + 1)
    walk(app, 0)
    for k, items in enumerate(out):
        print(f'  atspi [{label}] list {k}: {len(items)} children: {items}', flush=True)

results = []
def scenario(name, end_action, target_fn):
    print(f'== {name}', flush=True)
    wait(lambda: state['calm'], 'calm', 15); time.sleep(0.4)
    start = len(lines)
    with lock:
        (p, title) = centre(1, 0)
    glide(to_screen(p)); time.sleep(0.2)
    button(True); time.sleep(0.1)
    glide(to_screen((p[0], p[1] - 30)), 10)
    glide(to_screen(target_fn(p)), 30); linger(); time.sleep(0.4)
    end_action()
    time.sleep(2.0)
    with lock:
        ev = lines[start:]
    print(f'   {name}: dragged {title!r}; events {ev}', flush=True)
    results.append((name, title, ev))
    return ev

checks = [0, 0]
def check(name, ok):
    checks[0 if ok else 1] += 1
    print(f'check {name}: {"ok" if ok else "FAILED"}', flush=True)
def started(ev):
    return any(e.startswith('drag-begin column') for e in ev)
def put_back(ev):
    return any(e.startswith('put-back') for e in ev) and not any(e.startswith('drop column') for e in ev)

# A: drop on To do's second card.
def onto_todo(p):
    x, y, w, h, _ = cards[(0, 1)]; return (x + w / 2, y + h / 2)
if len(sys.argv) > 3 and sys.argv[3] == 'a11y':
    wait(lambda: state['calm'], 'calm', 15); time.sleep(1.0)
    atspi_snapshot('before')
    with lock:
        (p, title) = centre(1, 0)
    glide(to_screen(p)); time.sleep(0.2)
    button(True); time.sleep(0.1)
    glide(to_screen((p[0], p[1] - 30)), 10)
    glide(to_screen(onto_todo(p)), 30)
    time.sleep(2.0)  # the stand-in holds the gap; the tree settles
    atspi_snapshot(f'hovering To do with {title!r}')
    button(False)
    time.sleep(2.0)
    atspi_snapshot('after the drop')
    # Over the backlog: its stand-in row holds the gap (hidden from screen readers).
    wait(lambda: state['calm'], 'calm', 15); time.sleep(0.4)
    with lock:
        (p, title) = centre(1, 0)
        bx, by, bw, bh = state['backlog']
    glide(to_screen(p)); time.sleep(0.2)
    button(True); time.sleep(0.1)
    glide(to_screen((p[0], p[1] - 30)), 10)
    glide(to_screen((bx + bw / 2, by + 100)), 40); linger()
    wait(lambda: state['gap'] is not None and state['calm'], 'the gap opens')
    time.sleep(1.0)
    atspi_snapshot(f'hovering the backlog with {title!r} (gap at {state["gap"]})')
    button(False)
    time.sleep(2.0)
    atspi_snapshot('after the backlog drop')
    proc.terminate(); sys.exit(0)
ev = scenario('drop into To do', lambda: button(False), onto_todo)
check('drop into To do', started(ev) and 'drop column 0 taken true' in ev)
# B: out above the columns, then Escape.
def esc():
    tap(0xff1b); time.sleep(0.05); button(False)
ev = scenario('Escape over the header', esc, lambda p: (p[0] + 40, 20))
check('Escape over the header', started(ev) and put_back(ev))
# C: released over the header bar (no drop target there). Also: a drag starts after an
# Escape.
ev = scenario('dropped nowhere (header bar)', lambda: button(False), lambda p: (p[0] + 60, 22))
check('dropped nowhere (header bar)', started(ev) and put_back(ev))
# D: released outside the window (the shell's top bar, if any, or the screen edge).
ev = scenario('dropped outside the window', lambda: button(False), lambda p: (p[0], -off[1] + 2 if off[1] > 2 else -100))
check('dropped outside the window', started(ev) and put_back(ev))
# E: over the backlog: its rows part where the card's middle is, the gap follows the
# pointer down and closes when the pointer leaves; back over it and let go, it is taken.
print('== over the backlog', flush=True)
wait(lambda: state['calm'], 'calm', 15); time.sleep(0.4)
start = len(lines)
with lock:
    (p, title) = centre(1, 0)
    bx, by, bw, bh = state['backlog']
glide(to_screen(p)); time.sleep(0.2)
button(True); time.sleep(0.1)
glide(to_screen((p[0], p[1] - 30)), 10)
glide(to_screen((bx + bw / 2, by + 100)), 40); linger()
opened = wait(lambda: state['gap'] is not None and state['calm'], 'the gap opens')
first = state['gap']
glide(to_screen((bx + bw / 2, by + 250)), 20); linger()
followed = wait(lambda: state['gap'] is not None and first is not None and state['gap'] > first and state['calm'], 'the gap follows')
# Out over the header bar (no drop target there).
glide(to_screen((bx + bw / 2, 22)), 20); linger()
closed = wait(lambda: state['gap'] is None and state['calm'], 'the gap closes')
glide(to_screen((bx + bw / 2, by + 100)), 20); linger()
reopened = wait(lambda: state['gap'] is not None and state['calm'], 'the gap opens again')
button(False)
time.sleep(2.0)
with lock:
    ev = lines[start:]
print(f'   over the backlog: dragged {title!r}; gap at {first}; events {ev}', flush=True)
check('over the backlog: the gap opens, follows, closes, opens again', opened and followed and closed and reopened)
check('dropped on the backlog', started(ev) and 'drop backlog taken true' in ev and not put_back(ev))
wait(lambda: state['calm'] and state['gap'] is None, 'calm', 15)
with lock:
    print('final columns:', sorted(set((k for (k, n) in cards))), {k: sum(1 for (c, n) in cards if c == k) for k in range(3)}, flush=True)
print(f'checks: {checks[0]} ok, {checks[1]} failed', flush=True)
proc.terminate()
sys.exit(1 if checks[1] else 0)
