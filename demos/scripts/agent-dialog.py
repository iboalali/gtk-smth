#!/usr/bin/env python3
# The gallery's details dialog closed by Escape and by its close button through the
# agent (gtk-smth-agent), not through the headless shell's remote desktop: the first
# part of drive-dialog.py in a few lines. drive-dialog.py stays: its real keys and
# pointer are the point there, and only real input can swipe a bottom sheet down.
#
#   demos/scripts/agent-dialog.py target/debug/gallery
#
# It starts the demo with SMTH_GALLERY_DIALOG_PROBE=1 as drive-dialog.py does (photo 4's
# details opened from the grid, every frame of each opening and closing checked by the
# demo, the dialog opened again after it closes) and reads the demo's `check dialog:`
# lines at the end. A debug build (the agent is off in release builds). It needs no
# remote desktop: the app does the actions itself (any display does; the headless
# shell keeps the window off the desktop).
import os, subprocess, sys, threading
sys.dont_write_bytecode = True  # (no __pycache__ next to the scripts)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from smth_agent import launch

env = dict(os.environ, SMTH_GALLERY_DIALOG_PROBE='1')
with launch([sys.argv[1]], options='quiet', env=env, stdout=subprocess.PIPE) as app:
    lines = []
    threading.Thread(target=lambda: lines.extend(l.strip() for l in iter(app.process.stdout.readline, b'') for l in [l.decode()]), daemon=True).start()
    app.wait('present', 'dialog', timeout_ms=30000)
    app.wait()
    r = app.key('Escape')                                   # the dialog's own shortcut
    app.check('Escape closed the dialog', 'dialog' not in app.tree() or not app.find('dialog'))
    app.check('Escape ran the dialog\'s close shortcut', any('Adw' in k for k in r['keys']))
    app.wait('present', 'dialog', timeout_ms=30000)        # the probe opens it again
    app.wait()
    close = app.find('dialog > button "Close"')
    app.check('the dialog has a close button', len(close) == 1)
    if close:
        app.click(close[0])
        app.check('its close button closed it', not app.find('dialog'))
    app.wait('present', 'dialog', timeout_ms=30000)
    app.wait()
    demo = [l for l in lines if l.startswith('check ')]
    bad = [l for l in demo if not l.endswith(': ok')]
    app.check(f"the demo's own checks ({len(demo)}) of every frame", len(demo) >= 6 and not bad)
