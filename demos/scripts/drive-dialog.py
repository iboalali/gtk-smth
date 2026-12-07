#!/usr/bin/env python3
# Closes the gallery's details dialog with real (simulated) input through a headless
# GNOME Shell's remote desktop (org.gnome.Mutter.RemoteDesktop): Escape on the keyboard,
# a click on its close button, and, for a bottom sheet (SMTH_DIALOG=sheet), a swipe
# down half way and back (let go: it opens again) and then all the way (with the
# mouse on the sheet's drag handle, which the probe shows: see below). The tour (SMTH_GALLERY_DIALOG) closes it with `close()`; this is the check
# that what a user does is followed the same way, frame by frame. Run it inside the
# headless session (see demos/testing.md):
#
#   drive-dialog.py target/release/gallery
#   SMTH_DIALOG=sheet drive-dialog.py target/release/gallery
#
# It starts the demo with SMTH_GALLERY_DIALOG_PROBE=1 (maximized; it opens photo 4's
# details from the grid, says when the dialog is open and where its close button is,
# checks every frame of each opening and closing and prints `check dialog: ...` lines,
# and opens the dialog again after it has closed). Exit status 1 if anything failed.
# SMTH_RTL=1 and GSK_RENDERER=cairo in the environment work too.
import os, subprocess, sys, threading, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

# This moves the pointer and presses keys in the session it runs in, so it runs in the
# test session only (demos/scripts/headless.sh sets SMTH_TEST_SESSION to its own Wayland
# display), never on the desktop.
session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('drive-dialog.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/drive-dialog.py ...')

binary = sys.argv[1]
sheet = os.environ.get('SMTH_DIALOG') in ('sheet', 'bottom')
env = dict(os.environ, SMTH_GALLERY_DIALOG_PROBE='1')
proc = subprocess.Popen([binary], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
lines, cond = [], threading.Condition()
def reader():
    for line in proc.stdout:
        if not line.startswith('probe: pointer') or os.environ.get('SMTH_DRIVE_VERBOSE'):
            print(line, end='', flush=True)
        with cond:
            lines.append(line.strip())
            cond.notify_all()
threading.Thread(target=reader, daemon=True).start()

def wait_for(prefix, start, timeout=20):
    """The first line from `start` on that begins with `prefix` (None on a timeout)."""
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

def last_pointer():
    with cond:
        for line in reversed(lines):
            if line.startswith('probe: pointer '):
                x, y = line.split(' ')[2].split(',')
                return float(x), float(y)
    return None

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def rd(path, method, args=None, sig=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path,
                         'org.gnome.Mutter.RemoteDesktop' + ('' if path.endswith('RemoteDesktop') else '.Session'),
                         method, args, sig and GLib.VariantType(sig), 0, 5000, None)
rdsession = rd('/org/gnome/Mutter/RemoteDesktop', 'CreateSession', None, '(o)').unpack()[0]
rd(rdsession, 'Start')
cur = [0.0, 0.0]
def rel(dx, dy):
    rd(rdsession, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
    cur[0] += dx; cur[1] += dy
def move_to(x, y, steps=12):
    sx, sy = cur
    for k in range(1, steps + 1):
        rel(sx + (x - sx) * k / steps - cur[0], sy + (y - sy) * k / steps - cur[1]); time.sleep(0.016)
def click():
    for down in (True, False):
        rd(rdsession, 'NotifyPointerButton', GLib.Variant('(ib)', (0x110, down))); time.sleep(0.06)
def tap(keysym):
    for down in (True, False):
        rd(rdsession, 'NotifyKeyboardKeysym', GLib.Variant('(ub)', (keysym, down))); time.sleep(0.06)
def axis(dy, flags):
    rd(rdsession, 'NotifyPointerAxis', GLib.Variant('(ddu)', (0.0, dy, flags)))
FINISH, FINGER = 1, 4
ESCAPE = 0xff1b

failed = []
def expect(what, ok):
    print(f'driver: {what}: {"ok" if ok else "FAILED"}', flush=True)
    if not ok:
        failed.append(what)

def ready(start):
    line = wait_for('probe: ready', start, 30)
    if line is None:
        return None
    parts = dict(p.split('=') for p in line.split(' ')[2:])
    return {k: tuple(float(c) for c in v.split(',')) for k, v in parts.items()}

def closed(mark, what):
    done = wait_for('probe: finished', mark)
    expect(f'{what}: the dialog closed, the photo back on its tile', done is not None and 'committed=true' in done and 'open=false' in done)

at = ready(0)
expect('the demo opened the dialog', at is not None)
if at is None:
    proc.kill(); sys.exit(1)
# Find the window on the screen: to the corner (the pointer starts anywhere), in, and
# read where the window saw the pointer.
rel(-5000, -5000); cur[:] = [0.0, 0.0]; time.sleep(0.2)
move_to(600, 400); time.sleep(0.3)
seen = last_pointer()
expect('the window reports the pointer', seen is not None)
off = (600 - seen[0], 400 - seen[1]) if seen else (0, 0)
def to_screen(p): return (p[0] + off[0], p[1] + off[1])

# A click on the dialog's photo (nothing happens): the window is active, as under a
# user's hands.
move_to(*to_screen(at['photo'])); time.sleep(0.2); click(); time.sleep(0.4)
# (The first key the remote desktop sends may be lost: one that does nothing first.)
tap(0xffe1); time.sleep(0.2)

# Escape.
mark = len(lines)
tap(ESCAPE)
closed(mark, 'Escape')
at = ready(mark)
expect('the dialog opened again', at is not None)

# The close button.
if at is not None:
    time.sleep(0.3)
    mark = len(lines)
    move_to(*to_screen(at['close'])); time.sleep(0.3); click()
    closed(mark, 'the close button')
    at = ready(mark)
    expect('the dialog opened again', at is not None)

# A bottom sheet, swiped down: half way and back (let go: it opens again), then all the
# way. libadwaita takes a bottom sheet's swipe from a finger on a touchscreen, or from
# the mouse when the sheet shows its drag handle (the probe shows it: a dialog hides it);
# the swipe is the same either way. Touchpad swipes don't move a bottom sheet.
def press(down):
    rd(rdsession, 'NotifyPointerButton', GLib.Variant('(ib)', (0x110, down)))
if sheet and at is not None:
    start = to_screen(at['photo'])
    move_to(*start); time.sleep(0.3)
    mark = len(lines)
    press(True); time.sleep(0.05)
    for k in range(1, 13):
        move_to(start[0], start[1] + 12 * k, 1); time.sleep(0.016)
    time.sleep(0.3)
    for k in range(11, -1, -1):
        move_to(start[0], start[1] + 12 * k, 1); time.sleep(0.016)
    time.sleep(0.2)
    press(False)
    done = wait_for('probe: finished', mark)
    expect('swiped half way and back: the dialog open again, the photo in it', done is not None and 'committed=false' in done and 'open=true' in done)
    furthest = float(done.split('furthest=')[1]) if done else 0.0
    expect(f'the photo went part of the way ({furthest:.2f}) and back', 0.05 < furthest < 0.95)
    time.sleep(0.6)
    mark = len(lines)
    move_to(*start); time.sleep(0.2)
    press(True); time.sleep(0.05)
    for k in range(1, 31):
        move_to(start[0], start[1] + 15 * k, 1); time.sleep(0.016)
    press(False)
    closed(mark, 'swiped all the way')

time.sleep(0.3)
proc.kill()
with cond:
    checks = [l for l in lines if l.startswith('check ')]
bad = [l for l in checks if not l.endswith(': ok')]
expect(f"the demo's own checks ({len(checks)})", len(checks) >= 9 and not bad)
print(f'driver: {"FAILED: " + "; ".join(failed) if failed else "all ok"}', flush=True)
sys.exit(1 if failed else 0)
