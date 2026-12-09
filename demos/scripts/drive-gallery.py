#!/usr/bin/env python3
# Swipes the gallery's detail page back with real (simulated) fingers: a touchpad scroll
# with a finger source through a headless GNOME Shell's remote desktop
# (org.gnome.Mutter.RemoteDesktop), which libadwaita's navigation view takes for its
# swipe-back gesture. The tour (SMTH_GALLERY) has no pointer; this is the check that the
# shared elements follow a swipe. Run it inside the headless session (see
# demos/testing.md):
#
#   drive-gallery.py target/release/gallery
#
# It starts the gallery with SMTH_GALLERY_PROBE=1 (maximized; it opens a photo and says
# when it is ready), swipes half way and back and lets go (the page and the photo run
# back: a cancel), then swipes all the way (the photo lands in its tile); then, in a
# second gallery, swipes a little past half way and lets go (the page goes on by itself
# and pops: the frame it is let go in the page stands still, which is no turn). The
# gallery checks every frame of each and prints `check swipe: ...` lines; this script
# checks how each ended. Exit status 1 if anything failed. With SMTH_RTL=1 in the environment the
# swipe goes the other way.
import os, subprocess, sys, threading, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

# This moves the pointer of the session it runs in, so it runs in the test session only
# (demos/scripts/headless.sh sets SMTH_TEST_SESSION to its own Wayland display), never on
# the desktop.
session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('drive-gallery.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/drive-gallery.py ...')

binary = sys.argv[1]
rtl = bool(os.environ.get('SMTH_RTL'))
env = dict(os.environ, SMTH_GALLERY_PROBE='1')
lines, cond = [], threading.Condition()
def start():
    """Start a gallery; its lines go on after the last one's."""
    proc = subprocess.Popen([binary], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
    def reader():
        for line in proc.stdout:
            print(line, end='', flush=True)
            with cond:
                lines.append(line.strip())
                cond.notify_all()
    threading.Thread(target=reader, daemon=True).start()
    return proc
proc = start()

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

def into_the_window(mark):
    expect('the gallery opened a photo', wait_for('probe: ready', mark, 30) is not None)
    # Into the window: to the corner first (the pointer starts anywhere), then in.
    rel(-5000, -5000); time.sleep(0.2)
    for _ in range(10):
        rel(64, 40); time.sleep(0.02)
    time.sleep(0.3)

into_the_window(0)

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
expect('let go early: back on the detail page, the transition back at its sources',
       done is not None and 'committed=false' in done and 'on_detail=true' in done)
furthest = float(done.split('furthest=')[1]) if done else 0.0
expect(f'the photo went part of the way ({furthest:.2f}) and came back', 0.1 < furthest < 0.9)
time.sleep(0.5)

# All the way: the page pops and the photo lands in its tile.
mark = len(lines)
print('driver: swipe all the way', flush=True)
for _ in range(45):
    axis(back, FINGER); time.sleep(0.016)
axis(0.0, FINGER | FINISH)
done = wait_for('probe: finished', mark)
expect('swiped all the way: on the grid, the transition at its targets',
       done is not None and 'committed=true' in done and 'on_detail=false' in done)
time.sleep(0.5)
proc.kill()
proc.wait()

# A little past half way and let go: the page goes on by itself and pops, and the photo
# stays with it (the page stands still in the frame it is let go in, and the visible
# page changes: that is no turn, and the photo doesn't go its own way).
mark = len(lines)
proc = start()
into_the_window(mark)
mark = len(lines)
print('driver: swipe past half way and let go', flush=True)
for _ in range(20):
    axis(back, FINGER); time.sleep(0.016)
axis(0.0, FINGER | FINISH)
done = wait_for('probe: finished', mark)
expect('let go past half way: on the grid, the transition at its targets',
       done is not None and 'committed=true' in done and 'on_detail=false' in done)
time.sleep(0.5)
proc.kill()
with cond:
    checks = [l for l in lines if l.startswith('check ')]
bad = [l for l in checks if not l.endswith(': ok')]
expect(f'the gallery\'s own checks ({len(checks)})', len(checks) >= 12 and not bad)
print(f'driver: {"FAILED: " + "; ".join(failed) if failed else "all ok"}', flush=True)
sys.exit(1 if failed else 0)
