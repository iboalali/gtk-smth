#!/usr/bin/env python3
# Compares what the agent interface (gtk-smth-agent) says of a demo's window with what a
# screen reader gets over AT-SPI: the agent works names out in-process (GTK's own
# accessible attributes, through GTK's test functions, and GTK's naming rules), AT-SPI
# asks GTK itself. Run it inside the headless session (see demos/testing.md):
#
#   demos/scripts/headless.sh demos/scripts/check-agent-atspi.py target/debug/long-list target/debug/tabs …
#
# Each demo (a debug build: the agent is off in release builds) is started with
# GTK_SMTH_AGENT set to a socket of its own and GTK_A11Y=atspi. Once the window has
# settled, every node of the agent's tree (pruned, as an agent reads it) is looked up
# over AT-SPI by its box (AT-SPI's extents in window coordinates) and role, and the two
# names are compared; then every object AT-SPI shows with a name and a box in the window
# that the agent left out is listed. It prints the differences; with --strict it exits
# 1 if there are any (the differences found so far are in findings.md).
import json, os, socket, subprocess, sys, tempfile, time, shutil
import gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi

session = os.environ.get('SMTH_TEST_SESSION')
if not session or os.environ.get('WAYLAND_DISPLAY') != session:
    sys.exit('check-agent-atspi.py: not in the test session; run it as\n'
             '  demos/scripts/headless.sh demos/scripts/check-agent-atspi.py target/debug/<demo> …')

args = [a for a in sys.argv[1:] if not a.startswith('--')]
strict = '--strict' in sys.argv
if not args:
    sys.exit('usage: check-agent-atspi.py [--strict] target/debug/<demo> …')

# GTK's role nicks and the AT-SPI role names GTK gives them (gtkatspiutils.c), where
# they differ in more than spaces.
ROLES = {
    'button': {'push button'}, 'toggle-button': {'toggle button'}, 'checkbox': {'check box'},
    'search-box': {'entry'}, 'text-box': {'entry', 'text'}, 'tab': {'page tab'},
    'tab-list': {'page tab list'}, 'tab-panel': {'panel'}, 'img': {'image'},
    'window': {'frame', 'window'}, 'application': {'frame', 'window'}, 'generic': {'panel', 'filler'},
    'group': {'panel', 'grouping'}, 'scrollbar': {'scroll bar'}, 'combo-box': {'combo box'},
    'list-item': {'list item'}, 'grid-cell': {'table cell'}, 'spin-button': {'spin button'},
    'heading': {'heading'}, 'link': {'link'}, 'list': {'list', 'list box'}, 'slider': {'slider'},
    'row': {'table row'}, 'column-header': {'column header', 'filler'}, 'grid': {'table'},
    'tree-grid': {'tree table'}, 'navigation': {'landmark'},
}

def role_ok(nick, atspi_role):
    return atspi_role == nick.replace('-', ' ') or atspi_role in ROLES.get(nick, set())

def atspi_nodes(app):
    out = []
    def go(acc, depth):
        if depth > 60:
            return
        try:
            states = acc.get_state_set()
            role = acc.get_role_name()
            name = acc.get_name() or ''
            ext = None
            try:
                e = acc.get_extents(Atspi.CoordType.WINDOW)
                ext = (e.x, e.y, e.width, e.height)
            except Exception:
                pass
            out.append({'role': role, 'name': name, 'box': ext,
                        'showing': states.contains(Atspi.StateType.SHOWING)})
            for k in range(acc.get_child_count()):
                c = acc.get_child_at_index(k)
                if c is not None:
                    go(c, depth + 1)
        except Exception:
            pass
    go(app, 0)
    return out

def find_app(pid, timeout=20):
    end = time.time() + timeout
    while time.time() < end:
        desktop = Atspi.get_desktop(0)
        for k in range(desktop.get_child_count()):
            a = desktop.get_child_at_index(k)
            try:
                if a is not None and a.get_process_id() == pid and a.get_child_count() > 0:
                    return a
            except Exception:
                pass
        time.sleep(0.2)
    return None

def agent_nodes(tree):
    out = []
    def go(n, depth):
        out.append(n)
        for c in n.get('children', []):
            go(c, depth + 1)
    for c in tree.get('children', []):
        go(c, 1)
    return out

def close(a, b):
    return a is not None and b is not None and all(abs(x - y) <= 1 for x, y in zip(a, b))

total = {'compared': 0, 'same': 0, 'differ': 0, 'missing': 0, 'extra': 0}
tmp = tempfile.mkdtemp(prefix='smth-agent-atspi.')
try:
    for binary in args:
        demo = os.path.basename(binary)
        sock = os.path.join(tmp, demo + '.sock')
        env = dict(os.environ, GTK_A11Y='atspi', GTK_SMTH_AGENT=sock + ',quiet')
        proc = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            end = time.time() + 30
            s = None
            while time.time() < end:
                try:
                    s = socket.socket(socket.AF_UNIX)
                    s.connect(sock)
                    break
                except OSError:
                    s = None
                    time.sleep(0.05)
            if s is None:
                print(f'{demo}: the agent never listened (a release build?)')
                total['missing'] += 1
                continue
            f = s.makefile('rw')
            def call(**kw):
                f.write(json.dumps(kw) + '\n'); f.flush()
                return json.loads(f.readline())
            call(cmd='wait', until='settled', timeout_ms=15000)
            tree = call(cmd='tree', format='json')['tree']
            app = find_app(proc.pid)
            if app is None:
                print(f'{demo}: not on the accessibility bus')
                total['missing'] += 1
                continue
            # (The tree once more: AT-SPI may have woken things up.)
            call(cmd='wait', until='settled', timeout_ms=15000)
            tree = call(cmd='tree', format='json')['tree']
            theirs = atspi_nodes(app)
            win = tree['box']
            print(f'{demo}: {len(agent_nodes(tree))} agent nodes, {len(theirs)} AT-SPI objects')
            used = set()
            offsets = {}
            for n in agent_nodes(tree):
                box = tuple(round(v) for v in n['box'])
                # AT-SPI's extents leave out the parents' padding (see findings.md), which
                # adds up in nested boxes: paired by role and size, then the nearest place,
                # within 64 px.
                def dist(t):
                    return abs(t['box'][0] - box[0]) + abs(t['box'][1] - box[1])
                cands = [k for k, t in enumerate(theirs) if k not in used and t['box'] is not None and role_ok(n['role'], t['role'])
                         and abs(t['box'][2] - box[2]) <= 1 and abs(t['box'][3] - box[3]) <= 1 and dist(t) <= 64]
                cands.sort(key=lambda k: (theirs[k]['name'] != n.get('name', ''), dist(theirs[k])))
                if not cands:
                    # The same name nearby, in another role or box?
                    named = [t for t in theirs if n.get('name') and t['name'] == n.get('name')]
                    hint = f'; AT-SPI has {named[0]["role"]} {named[0]["name"]!r} at {named[0]["box"]}' if named else ''
                    print(f'  missing over AT-SPI: [{n["id"]}] {n["role"]} {n.get("name", "")!r} @{box}{hint}')
                    total['missing'] += 1
                    continue
                k = cands[0]
                used.add(k)
                t = theirs[k]
                total['compared'] += 1
                off = (box[0] - t['box'][0], box[1] - t['box'][1])
                if off != (0, 0):
                    offsets[off] = offsets.get(off, 0) + 1
                if t['name'] == n.get('name', ''):
                    total['same'] += 1
                else:
                    total['differ'] += 1
                    print(f'  name differs: [{n["id"]}] {n["role"]} agent {n.get("name", "")!r} ({n.get("name_from", "-")}), AT-SPI {t["name"]!r}')
            if offsets:
                common = sorted(offsets.items(), key=lambda kv: -kv[1])[:6]
                print('  boxes paired at an offset (agent − AT-SPI: count): ' + ', '.join(f'{o}: {c}' for o, c in common))
            agent_boxes = [tuple(round(v) for v in n['box']) for n in agent_nodes(tree)]
            by_box = {}
            for n in agent_nodes(tree):
                by_box.setdefault(tuple(round(v) for v in n['box']), []).append(n.get('name', '') + ' ' + n.get('values', {}).get('placeholder', ''))
            def names_near(ab):
                return ' '.join(by_box.get(ab, []))
            for k, t in enumerate(theirs):
                b = t['box']
                if k in used or not t['name'] or not t['showing'] or b is None or b[2] <= 0 or b[3] <= 0:
                    continue
                # The window itself (the agent's header line) and what says its title.
                if t['name'] == tree.get('name') and (t['role'] in ('frame', 'window', 'label', 'grouping', 'panel')):
                    continue
                if b[0] < 0 or b[1] < 0 or b[0] + b[2] > win[2] + 1 or b[1] + b[3] > win[3] + 1:
                    continue
                # Left out on purpose: a label whose text its parent's name says, a control
                # repeated inside itself (a drop-down's button), the window's own title.
                if t['role'] in ('label', 'toggle button', 'frame', 'window', 'panel', 'filler'):
                    if any(b[2] <= ab[2] + 1 and b[3] <= ab[3] + 1 and abs(b[0] - ab[0]) <= 24 + ab[2] and abs(b[1] - ab[1]) <= 24 + ab[3]
                           and (t['name'] in names_near(ab)) for ab in agent_boxes):
                        continue
                print(f'  only over AT-SPI: {t["role"]} {t["name"]!r} @{b}')
                total['extra'] += 1
        finally:
            proc.terminate()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()
finally:
    shutil.rmtree(tmp, ignore_errors=True)
print(f'compared {total["compared"]}: {total["same"]} names the same, {total["differ"]} different; '
      f'{total["missing"]} agent nodes not found over AT-SPI, {total["extra"]} AT-SPI objects the agent left out')
sys.exit(1 if strict and (total['differ'] or total['missing'] or total['extra']) else 0)
