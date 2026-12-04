#!/usr/bin/env python3
# EXPERIMENT (spike for shared-element-design.md, not a tour): runs
# `spike_nav_follow` and, when it prints `swipe-ready`, swipes the navigation view back
# with a touchpad scroll (finger source) through a headless GNOME Shell's remote desktop
# (org.gnome.Mutter.RemoteDesktop). Run it inside the headless session (see
# demos/README.md):
#   spike-nav-swipe.py target/release/examples/spike_nav_follow <sign> commit|cancel
# sign -1 swipes back (natural scrolling); `commit` goes all the way, `cancel` goes half
# way and back. The spike's `frame` lines show the page offset and the shared element
# following it.
import subprocess, sys, time, os, threading
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

binary, sign, mode = sys.argv[1], float(sys.argv[2]), sys.argv[3]
proc = subprocess.Popen([binary], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=os.environ)
ready = threading.Event()
def reader():
    for line in proc.stdout:
        print(line, end='', flush=True)
        if line.startswith('swipe-ready'):
            ready.set()
threading.Thread(target=reader, daemon=True).start()

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def rd(path, method, args=None, sig=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path,
                         'org.gnome.Mutter.RemoteDesktop' + ('' if path.endswith('RemoteDesktop') else '.Session'),
                         method, args, sig and GLib.VariantType(sig), 0, 5000, None)
sp = rd('/org/gnome/Mutter/RemoteDesktop', 'CreateSession', None, '(o)').unpack()[0]
rd(sp, 'Start')
def rel(dx, dy):
    rd(sp, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
def axis(dx, flags):
    rd(sp, 'NotifyPointerAxis', GLib.Variant('(ddu)', (dx, 0.0, flags)))
FINISH, FINGER = 1, 4

ready.wait(30)
# Into the window: to the corner first (the pointer starts anywhere), then in.
rel(-5000, -5000); time.sleep(0.2)
for _ in range(10):
    rel(64, 40); time.sleep(0.02)
time.sleep(0.3)
print('driver: swipe start', flush=True)
for _ in range(40 if mode == 'commit' else 25):
    axis(sign * 10.0, FINGER); time.sleep(0.016)
time.sleep(0.5)
if mode == 'cancel':
    print('driver: swipe back', flush=True)
    for _ in range(25):
        axis(-sign * 10.0, FINGER); time.sleep(0.016)
print('driver: lift', flush=True)
axis(0.0, FINGER | FINISH)
time.sleep(2)
proc.kill()
