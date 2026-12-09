#!/usr/bin/env python3
# Checks what a screen reader sees of the springs demo's canvas, over AT-SPI: the boxes
# of the canvas (TransitionLayer::register_bounds) aren't widgets, and each has an
# accessible object of its own (SharedBounds::accessible). Run it inside the headless
# session (see demos/testing.md):
#
#   check-springs-a11y.py target/release/springs
#
# First it starts the demo as it is and checks the tree once the canvas is shown,
# untouched: the boxes were registered before the canvas was in a window, and nothing
# has had the focus (the boxes aren't attached to their group yet; see bounds_a11y.rs).
# Then it starts the demo with SMTH_SPRINGS_PROBE=1 (it opens box 3 with the focus on the
# canvas and says when it is ready), clicks on the page's text to make the window
# active, and goes back twice: with Alt+Left (Alt+Right right to left) on the keyboard (through the headless
# shell's remote desktop), and, after opening box 3 again with its number key, with the
# page's back button pressed through AT-SPI's action interface. Each time, once the page
# has closed into the box, it checks the tree: the canvas, a group under it, six buttons
# named "Box 1" to "Box 6" inside the canvas's extents, shown, each a child of the group
# at its place, and box 3 focused with the
# canvas (the keyboard focus is back on the canvas, as on the row a page opens from).
# Exit status 1 if anything failed. With SMTH_RTL=1 in the environment the demo is
# right to left.
import os, subprocess, sys, threading, time
import gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi

# It presses buttons of the session it runs in, so it runs in the test session only
# (demos/scripts/headless.sh sets SMTH_TEST_SESSION to its own Wayland display).
session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('check-springs-a11y.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/check-springs-a11y.py ...')

binary = sys.argv[1]
lines, cond = [], threading.Condition()
def reader():
    for line in proc.stdout:
        print(line, end='', flush=True)
        with cond:
            lines.append(line.strip())
            cond.notify_all()
def start(**extra):
    global proc
    lines.clear()
    proc = subprocess.Popen([binary], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True,
                            env=dict(os.environ, GTK_A11Y='atspi', **extra))
    threading.Thread(target=reader, daemon=True).start()

def stop():
    proc.terminate()
    try:
        proc.wait(5)
    except subprocess.TimeoutExpired:
        proc.kill()

def wait_for(prefix, start=0, timeout=20):
    end = time.time() + timeout
    with cond:
        while True:
            for line in lines[start:]:
                if line.startswith(prefix):
                    return line
            left = end - time.time()
            if left <= 0:
                return None
            cond.wait(left)

def until(what, f, timeout=10):
    """f() once it is truthy (None on a timeout)."""
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = f()
        except Exception:
            v = None
        if v:
            return v
        time.sleep(0.1)
    print(f'timed out: {what}', flush=True)
    return None

def children(node):
    return [node.get_child_at_index(i) for i in range(node.get_child_count())]

def find(node, match, depth=0):
    if depth > 40:
        return None
    try:
        if match(node):
            return node
        kids = children(node)
    except Exception:
        return None
    for k in kids:
        r = find(k, match, depth + 1)
        if r:
            return r
    return None

def app():
    desktop = Atspi.get_desktop(0)
    return next((a for a in children(desktop) if a and 'springs' in (a.get_name() or '').lower()), None)

failed = 0
def check(what, ok, detail=''):
    global failed
    print(f'check a11y: {what}: {"ok" if ok else "FAILED"}{(" (" + detail + ")") if detail and not ok else ""}', flush=True)
    failed += 0 if ok else 1

from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def rd(path, method, args=None, sig=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path,
                         'org.gnome.Mutter.RemoteDesktop' + ('' if path.endswith('RemoteDesktop') else '.Session'),
                         method, args, sig and GLib.VariantType(sig), 0, 5000, None)
rdsession = rd('/org/gnome/Mutter/RemoteDesktop', 'CreateSession', None, '(o)').unpack()[0]
rd(rdsession, 'Start')
def rel(dx, dy):
    rd(rdsession, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
def click():
    for state in (True, False):
        rd(rdsession, 'NotifyPointerButton', GLib.Variant('(ib)', (0x110, state))); time.sleep(0.05)
def keys(*keysyms):
    for k in keysyms:
        rd(rdsession, 'NotifyKeyboardKeysym', GLib.Variant('(ub)', (k, True))); time.sleep(0.05)
    for k in reversed(keysyms):
        rd(rdsession, 'NotifyKeyboardKeysym', GLib.Variant('(ub)', (k, False))); time.sleep(0.05)
ALT, THREE = 0xffe9, 0x33
# (Back is Alt+Left, Alt+Right right to left.)
BACK = 0xff53 if os.environ.get('SMTH_RTL') else 0xff51

def showing(n):
    n.clear_cache()
    return n.get_state_set().contains(Atspi.StateType.SHOWING)
def canvas_shown():
    a.clear_cache()
    c = find(a, lambda n: n.get_name() == 'Canvas with six boxes')
    return c is not None and showing(c)
def back_button():
    a.clear_cache()
    return find(a, lambda n: n.get_role() == Atspi.Role.BUTTON and n.get_name() == 'Back' and showing(n))

def check_tree(how, returned=True):
    """The tree once the page has closed into box 3 (`how` it was closed); or, not
    `returned`, as the demo starts, before anything has had the focus."""
    a.clear_cache()
    canvas = until('the canvas', lambda: find(a, lambda n: n.get_name() == 'Canvas with six boxes'))
    check(f'{how}: the canvas is in the tree', canvas is not None)
    if canvas is None:
        return
    canvas.clear_cache()
    groups = [c for c in children(canvas) if c.get_role() == Atspi.Role.GROUPING]
    check(f'{how}: one group under the canvas', len(groups) == 1, str([c.get_role_name() for c in children(canvas)]))
    boxes = children(groups[0]) if groups else []
    names = [b.get_name() for b in boxes]
    check(f'{how}: six boxes, in order', names == [f'Box {k}' for k in range(1, 7)], str(names))
    check(f'{how}: each a button', bool(boxes) and all(b.get_role() == Atspi.Role.BUTTON for b in boxes), str([b.get_role_name() for b in boxes]))
    ce = canvas.get_extents(Atspi.CoordType.WINDOW)
    def inside(b):
        e = b.get_extents(Atspi.CoordType.WINDOW)
        return e.width > 0 and e.height > 0 and e.x >= ce.x - 1 and e.y >= ce.y - 1 and e.x + e.width <= ce.x + ce.width + 1 and e.y + e.height <= ce.y + ce.height + 1
    check(f'{how}: each inside the canvas', bool(boxes) and all(inside(b) for b in boxes),
          str([(e.x, e.y, e.width, e.height) for e in (b.get_extents(Atspi.CoordType.WINDOW) for b in boxes)]) + f' in {(ce.x, ce.y, ce.width, ce.height)}')
    check(f'{how}: each focusable', bool(boxes) and all(b.get_state_set().contains(Atspi.StateType.FOCUSABLE) for b in boxes))
    shown = [b.get_state_set().contains(Atspi.StateType.SHOWING) and b.get_state_set().contains(Atspi.StateType.VISIBLE) for b in boxes]
    check(f'{how}: each shown', bool(boxes) and all(shown), str(shown))
    parents = [b.get_parent() for b in boxes]
    check(f'{how}: each a child of the group', bool(boxes) and all(p is not None and p.get_role() == Atspi.Role.GROUPING for p in parents),
          str([p and p.get_role_name() for p in parents]))
    indices = [b.get_index_in_parent() for b in boxes]
    check(f'{how}: each at its place in the group', indices == list(range(len(boxes))), str(indices))
    if not returned:
        return
    def focused():
        for b in boxes:
            b.clear_cache()
        return [b.get_name() for b in boxes if b.get_state_set().contains(Atspi.StateType.FOCUSED)]
    got = until('box 3 focused', focused, timeout=5) or focused()
    check(f'{how}: box 3 has the focus after the return, and only it', got == ['Box 3'], str(got))
    canvas.clear_cache()
    check(f'{how}: the canvas has the keyboard focus', canvas.get_state_set().contains(Atspi.StateType.FOCUSED))

try:
    # As it starts, untouched: the boxes were registered before the canvas was in a
    # window, and nothing has had the focus yet.
    start()
    a = until('the app on the bus', app, timeout=30)
    if a is None:
        sys.exit('check-springs-a11y.py: the demo is not on the accessibility bus')
    check('start: the canvas shown', until('the canvas shown', canvas_shown, timeout=20))
    check_tree('start', returned=False)
    stop()
    time.sleep(0.5)

    start(SMTH_SPRINGS_PROBE='1')
    if not wait_for('probe: ready', timeout=30):
        sys.exit('check-springs-a11y.py: the demo never got ready')
    a = until('the app on the bus', app)
    if a is None:
        sys.exit('check-springs-a11y.py: the demo is not on the accessibility bus')
    # Into the window, on the page's text (nothing there takes a click), and click: the
    # window is active, as under a user's hands.
    rel(-5000, -5000); time.sleep(0.2)
    for _ in range(10):
        rel(64, 50); time.sleep(0.02)
    time.sleep(0.3)
    click(); time.sleep(0.5)

    # Back with the keyboard (Alt+Left), as a screen reader user goes back.
    keys(ALT, BACK)
    check('Alt+Left: back on the canvas', until('the canvas shown', canvas_shown, timeout=20))
    time.sleep(1.0)
    check_tree('Alt+Left')

    # Open box 3 again from the keyboard (its number), and back with the page's back
    # button pressed through AT-SPI's action interface.
    keys(THREE)
    back = until('the back button', back_button, timeout=20)
    check('3: box 3 opened again, with a back button', back is not None)
    time.sleep(1.0)
    if back is not None:
        back.get_action_iface().do_action(0)
    check('back button: back on the canvas', until('the canvas shown', canvas_shown, timeout=20))
    time.sleep(1.0)
    check_tree('back button')
finally:
    stop()
print(f'checks: {failed} failed', flush=True)
sys.exit(1 if failed else 0)
