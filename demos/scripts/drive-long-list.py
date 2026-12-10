#!/usr/bin/env python3
# Swipes the long-list demo's row page back with real (simulated) fingers: a touchpad
# scroll with a finger source through a headless GNOME Shell's remote desktop
# (org.gnome.Mutter.RemoteDesktop), which libadwaita's navigation view takes for its
# swipe-back gesture. The tour (SMTH_LIST_TOUR) has no pointer; this is the check that
# an element flies back to a list row (or, with SMTH_OPEN_FAR=1, over the edge of the
# list to a row that isn't built) under the fingers. It moves the pointer, so it runs
# in the test session only:
#
#   demos/scripts/headless.sh demos/scripts/drive-long-list.py target/release/long-list
#
# It starts the demo with SMTH_LIST_PROBE=1 (maximized; it opens a row and says when it
# is ready), swipes half way and back and lets go (the element goes back to the page: a
# cancel), then swipes all the way (it lands in its row, or leaves over the list's
# edge). The demo checks every frame of both and prints `check swipe: ...` lines; this
# script checks how each ended. Exit status 1 if anything failed. With SMTH_RTL=1 in the
# environment the swipe goes the other way; SMTH_OPEN=row swipes a row that opened as a
# container; SMTH_GRID=1 the grid view. SMTH_SWIPES=n swipes all the way n times (with
# SMTH_FRAME_LOG=1 the demo prints every frame of each).
import os, subprocess, sys, threading, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

# This moves the pointer of the session it runs in, so it runs in the test session only
# (demos/scripts/headless.sh sets SMTH_TEST_SESSION to its own Wayland display), never on
# the desktop.
session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('drive-long-list.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/drive-long-list.py ...')

binary = sys.argv[1]
rtl = bool(os.environ.get('SMTH_RTL'))
env = dict(os.environ, SMTH_LIST_PROBE='1')
proc = subprocess.Popen([binary], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
lines, cond = [], threading.Condition()
def reader():
    for line in proc.stdout:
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

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def rd(path, method, args=None, sig=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path,
                         'org.gnome.Mutter.RemoteDesktop' + ('' if path.endswith('RemoteDesktop') else '.Session'),
                         method, args, sig and GLib.VariantType(sig), 0, 5000, None)
session = rd('/org/gnome/Mutter/RemoteDesktop', 'CreateSession', None, '(o)').unpack()[0]
rd(session, 'Start')
def rel(dx, dy):
    rd(session, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
def axis(dx, flags):
    rd(session, 'NotifyPointerAxis', GLib.Variant('(ddu)', (dx, 0.0, flags)))
FINISH, FINGER = 1, 4
# Fingers moving towards the end edge pull the page back (natural scrolling); the
# scroll deltas run the other way.
back = 10.0 if rtl else -10.0

failed = []
def expect(what, ok):
    print(f'driver: {what}: {"ok" if ok else "FAILED"}', flush=True)
    if not ok:
        failed.append(what)

expect('the demo opened a row', wait_for('probe: ready', 0, 30) is not None)
# Into the window: to the corner first (the pointer starts anywhere), then in.
rel(-5000, -5000); time.sleep(0.2)
for _ in range(10):
    rel(64, 40); time.sleep(0.02)
time.sleep(0.3)

# Half way, back again, and let go: a cancel.
mark = len(lines)
print('driver: swipe half way and back', flush=True)
for _ in range(25):
    axis(back, FINGER); time.sleep(0.016)
time.sleep(0.4)
for _ in range(25):
    axis(-back, FINGER); time.sleep(0.016)
axis(0.0, FINGER | FINISH)
done = wait_for('probe: finished', mark)
expect('the swipe was followed', wait_for('probe: started', mark, 1) is not None and done is not None)
expect('let go early: back on the page, the transition back at its sources',
       done is not None and 'committed=false' in done and 'on_page=true' in done)
furthest = float(done.split('furthest=')[1]) if done else 0.0
expect(f'it went part of the way ({furthest:.2f}) and came back', 0.1 < furthest < 0.9)
time.sleep(0.5)

# All the way: the page pops and the element lands in its row (or leaves over the
# list's edge). With SMTH_SWIPES=n, n times (the demo opens a row again after each).
rounds = max(1, int(os.environ.get('SMTH_SWIPES', '1')))
for n in range(rounds):
    if n > 0:
        expect(f'the demo opened a row again ({n + 1})', wait_for('probe: ready', mark, 30) is not None)
        time.sleep(0.5)
    mark = len(lines)
    print('driver: swipe all the way', flush=True)
    for _ in range(45):
        axis(back, FINGER); time.sleep(0.016)
    axis(0.0, FINGER | FINISH)
    done = wait_for('probe: finished', mark)
    expect('swiped all the way: on the list, the transition at its targets',
           done is not None and 'committed=true' in done and 'on_page=false' in done)
    time.sleep(0.5)
proc.kill()
with cond:
    checks = [l for l in lines if l.startswith('check ')]
bad = [l for l in checks if not l.endswith(': ok')]
expect(f'the demo\'s own checks ({len(checks)})', len(checks) >= 10 and not bad)
print(f'driver: {"FAILED: " + "; ".join(failed) if failed else "all ok"}', flush=True)
sys.exit(1 if failed else 0)
