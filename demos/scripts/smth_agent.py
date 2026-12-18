#!/usr/bin/env python3
"""A small client for gtk-smth-agent, the agent interface of gtk-smth apps.

Standard library only. It starts an app with the agent's switch set to a socket of its
own (or connects to a running app's socket) and speaks the agent's protocol over it:
one JSON object per line each way. Every reply that isn't `ok` raises `AgentError`,
which carries the agent's `code`, `message` and `hint`.

    import sys
    from smth_agent import launch

    with launch([sys.argv[1]], options='quiet') as app:   # GTK_SMTH_AGENT=<socket>,quiet
        app.wait()                                       # until settled
        print(app.tree())                                # the compact tree
        row = app.find('list-item "Row 2: *"')[0]        # ids of what matches
        reply = app.click(f'[{row}] > button "Open"')    # an id or a query
        print(reply['diff'])                             # what changed, once settled
        app.key('Escape')                                # to the window's focus
        app.type('search-box', 'garden')                 # into a text box
        app.select('combo-box "Store order"', option='Number ↓')
        app.picture(path='/tmp/x.png', max_side=800)     # the window, marked by id
        app.check('the filter shows rows', app.find('list-item "* garden *"'))
    # prints `checks: N ok, M failed` and exits 1 on a failure, if `check` was used

Inside the headless session only for the scripts that need real input; the agent itself
needs no session (see `docs/agent-design.md` and the `gtk-smth-agent` crate docs).
`launch(argv, session='hidden')` starts the app in a hidden session of its own instead:
a private, invisible GNOME session with the owner's look, where real input needs no
dialog and never reaches the owner's pointer or keyboard (`size='1280x800'`, `scale=2`,
`view=True`). It is `gtk-smth-mcp --run-hidden` (the binary from `GTK_SMTH_MCP`, this
checkout's `target/debug`, or `PATH`), and it ends with the app.

The methods, one per command: `hello`, `windows`, `tree`, `node`, `find`, `motion`,
`wait`, `picture`, and `act` with one method per action: `click` (`activate`), `focus`,
`type`, `key`, `toggle`, `check_box`, `uncheck`, `expand`, `collapse`, `select`,
`unselect`, `set_value`, `scroll_to`, `scroll`, `drag`, `action`, and the actions only
real input has: `long_press`, `hover`, `tap`, `swipe`. Options of a command are keyword
arguments (`settle=False`, `result='tree'`, `timeout_ms=…`, `window=…`); `real=True` on an
action uses the real pointer, keyboard or touchscreen (`app.click(x, real=True,
count=2)`), and `real()` says whether real input works here, and why not. (On a desktop
the first real action waits for the owner's approval in the portal's dialog: `real(start=
True)` first, with the socket's `timeout` long enough.)
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time

__all__ = ['App', 'AgentError', 'launch', 'connect', 'hidden_argv']


class AgentError(Exception):
    """A reply with `ok: false`."""

    def __init__(self, reply):
        e = reply.get('error', {})
        self.code = e.get('code')
        self.hint = e.get('hint')
        self.reply = reply
        super().__init__(f"{self.code}: {e.get('message')}" + (f" (hint: {self.hint})" if self.hint else ''))


class App:
    """A connection to an app's agent socket (and the app, if this started it)."""

    def __init__(self, path, process=None, tmpdir=None, timeout=60, stop_s=5):
        self.path = path
        self.process = process
        self._tmpdir = tmpdir
        self._stop_s = stop_s
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock.settimeout(timeout)
        self._sock.connect(path)
        self._file = self._sock.makefile('rb')
        self._next = 0
        self.passed = []
        self.failed = []

    # The protocol.

    def call(self, cmd, **args):
        """Sends one command and returns its reply (a dict); raises `AgentError` if it failed."""
        self._next += 1
        request = {'id': self._next, 'cmd': cmd}
        request.update({k: v for k, v in args.items() if v is not None})
        self._sock.sendall(json.dumps(request).encode() + b'\n')
        line = self._file.readline()
        if not line:
            raise ConnectionError('the app closed the connection')
        reply = json.loads(line)
        if not reply.get('ok'):
            raise AgentError(reply)
        return reply

    # Reading.

    def hello(self):
        return self.call('hello')

    def windows(self, **kw):
        return self.call('windows', **kw)['windows']

    def tree(self, root=None, **kw):
        """The compact tree as text (`format='json'` for the JSON form's `tree`)."""
        r = self.call('tree', root=root, **kw)
        return r['tree']

    def node(self, target, **kw):
        return self.call('node', target=target, **kw)

    def find(self, query, **kw):
        """The ids of the nodes `query` matches (a list; empty if none)."""
        return self.call('find', query=query, **kw)['ids']

    def lines(self, query, **kw):
        """The tree lines of the nodes `query` matches."""
        return self.call('find', query=query, **kw)['lines']

    def motion(self, **kw):
        return self.call('motion', **kw)['moving']

    def wait(self, until='settled', target=None, value=None, **kw):
        """Waits for `until` (settled, smth-idle, present, absent, visible, enabled,
        focused, selected, checked, text) and returns the reply (`line` for a node)."""
        return self.call('wait', until=until, target=target, value=value, **kw)

    def picture(self, path=None, **kw):
        """A picture of the window with numbered marks: written to `path` (absolute) if
        given, else the PNG's bytes are in the reply's `png_bytes`."""
        r = self.call('picture', path=path, **kw)
        if 'png' in r:
            import base64
            r['png_bytes'] = base64.b64decode(r['png'])
        return r

    # Acting. Each returns the reply: `diff` (by default), `settled`, `line` (the
    # target's line after), `via` (the entry point the app used), …

    def act(self, action, target=None, **kw):
        return self.call('act', action=action, target=target, **kw)

    def click(self, target, **kw):
        return self.act('click', target, **kw)

    activate = click

    def focus(self, target, **kw):
        return self.act('focus', target, **kw)

    def type(self, target, text, replace=None, **kw):
        return self.act('type', target, text=text, replace=replace, **kw)

    def key(self, key, target=None, **kw):
        """One key or several (`'Tab Tab Return'`, `'ctrl+a'`), to the focus (or `target`)."""
        return self.act('key', target, key=key, **kw)

    def toggle(self, target, on=None, **kw):
        return self.act('toggle', target, on=on, **kw)

    def check_box(self, target, **kw):
        return self.act('check', target, **kw)

    def uncheck(self, target, **kw):
        return self.act('uncheck', target, **kw)

    def expand(self, target, **kw):
        return self.act('expand', target, **kw)

    def collapse(self, target, **kw):
        return self.act('collapse', target, **kw)

    def select(self, target, option=None, index=None, extend=None, **kw):
        return self.act('select', target, option=option, index=index, extend=extend, **kw)

    def unselect(self, target, **kw):
        return self.act('unselect', target, **kw)

    def set_value(self, target, value, **kw):
        return self.act('set_value', target, value=value, **kw)

    def scroll_to(self, target, **kw):
        return self.act('scroll_to', target, **kw)

    def scroll(self, target, dx=0, dy=0, **kw):
        return self.act('scroll', target, dx=dx, dy=dy, **kw)

    def drag(self, target, to, steps=None, drop=None, **kw):
        """Reorders a child of an `AnimatedContainer`: `to` an id or query, or `{'x':…, 'y':…}`."""
        return self.act('drag', target, to=to, steps=steps, drop=drop, **kw)

    def action(self, name, param=None, target=None, **kw):
        return self.act('action', target, name=name, param=param, **kw)

    # Real input only (the pointer, keyboard and touchscreen of the session).

    def long_press(self, target, ms=None, **kw):
        return self.act('long_press', target, ms=ms, **kw)

    def hover(self, target, ms=None, **kw):
        return self.act('hover', target, ms=ms, **kw)

    def tap(self, target, **kw):
        return self.act('tap', target, **kw)

    def swipe(self, target, dx=0, dy=0, **kw):
        """A touch swipe (`source='touchpad'`: a two-finger touchpad swipe) by dx, dy pixels."""
        return self.act('swipe', target, dx=dx, dy=dy, **kw)

    def real(self, start=None):
        """Whether real input works here (`available`, `reason`, `backend`, `state`)."""
        return self.call('real', start=start)

    # Checks, as the tours print them.

    def check(self, what, ok):
        """Prints `check <what>: ok` or `: FAILED` and remembers it."""
        print(f"check {what}: {'ok' if ok else 'FAILED'}", flush=True)
        (self.passed if ok else self.failed).append(what)
        return bool(ok)

    def close(self):
        try:
            self._file.close()
            self._sock.close()
        except OSError:
            pass
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(self._stop_s)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        if self._tmpdir is not None:
            self._tmpdir.cleanup()

    def __enter__(self):
        return self

    def __exit__(self, kind, value, tb):
        self.close()
        if self.passed or self.failed:
            print(f'checks: {len(self.passed)} ok, {len(self.failed)} failed', flush=True)
            if self.failed and kind is None:
                sys.exit(1)
        return False


def mcp_binary():
    """The `gtk-smth-mcp` to run hidden sessions with: `GTK_SMTH_MCP`, else this
    checkout's debug build, else the one on `PATH`."""
    named = os.environ.get('GTK_SMTH_MCP')
    if named:
        return named
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'target', 'debug', 'gtk-smth-mcp')
    if os.access(here, os.X_OK):
        return os.path.normpath(here)
    found = shutil.which('gtk-smth-mcp')
    if not found:
        raise FileNotFoundError('gtk-smth-mcp not found: build it (cargo build -p gtk-smth-agent) or set GTK_SMTH_MCP')
    return found


def hidden_argv(argv, size=None, scale=None, view=False, mcp=None):
    """`argv` run in a hidden session of its own (`gtk-smth-mcp --run-hidden`)."""
    head = [mcp or mcp_binary(), '--run-hidden']
    if size:
        head += ['--size', size]
    if scale:
        head += ['--scale', str(scale)]
    if view:
        head.append('--view')
    return head + list(argv)


def launch(argv, options=None, env=None, timeout=30, stdout=subprocess.DEVNULL,
           session=None, size=None, scale=None, view=False):
    """Starts `argv` with `GTK_SMTH_AGENT` set to a socket in a new temporary directory
    (with `options`, e.g. `'quiet'`), waits until it listens and connects.
    `session='hidden'`: in a hidden session of its own (`size`, `scale`, `view`), which
    `close()` ends with the app."""
    if session not in (None, 'current', 'hidden'):
        raise ValueError(f"session is 'current' or 'hidden', not {session!r}")
    hidden = session == 'hidden'
    if not hidden and (size or scale or view):
        raise ValueError("size, scale and view are for session='hidden'")
    tmpdir = tempfile.TemporaryDirectory(prefix='smth-agent-')
    path = os.path.join(tmpdir.name, 'agent.sock')
    e = dict(os.environ if env is None else env)
    e['GTK_SMTH_AGENT'] = path + (f',{options}' if options else '')
    if hidden:
        argv = hidden_argv(argv, size, scale, view)
        timeout += 30
    process = subprocess.Popen(argv, env=e, stdout=stdout, stderr=subprocess.DEVNULL)
    end = time.time() + timeout
    while True:
        if process.poll() is not None:
            tmpdir.cleanup()
            raise RuntimeError(f'{argv[0]} exited ({process.returncode}) before it listened')
        try:
            return App(path, process, tmpdir, stop_s=20 if hidden else 5)
        except (FileNotFoundError, ConnectionRefusedError):
            if time.time() > end:
                if hidden:
                    # (The session stops the app and itself on SIGTERM.)
                    process.terminate()
                    try:
                        process.wait(20)
                    except subprocess.TimeoutExpired:
                        process.kill()
                else:
                    process.kill()
                process.wait()
                tmpdir.cleanup()
                raise TimeoutError(f'{argv[0]} never listened on {path}')
            time.sleep(0.02)


def connect(path):
    """Connects to an app already running with the agent on (its socket's path)."""
    return App(path)


if __name__ == '__main__':
    # `smth_agent.py <socket> <cmd> [json args]`: one command, its reply printed.
    # `smth_agent.py hidden [--size WxH] [--scale S] [--view] <program> [args]`: the
    # program in a hidden session of its own, with the agent on; prints the socket's path
    # and runs until the program ends or Ctrl+C.
    if len(sys.argv) >= 3 and sys.argv[1] == 'hidden':
        args = sys.argv[2:]
        opts = {}
        while args and args[0] in ('--size', '--scale', '--view'):
            if args[0] == '--view':
                opts['view'] = True
                args = args[1:]
            else:
                opts[args[0][2:]] = args[1]
                args = args[2:]
        with launch(args, session='hidden', stdout=None, **opts) as app:
            print(app.path, flush=True)
            try:
                app.process.wait()
            except KeyboardInterrupt:
                pass
        sys.exit(0)
    if len(sys.argv) < 3:
        sys.exit('usage: smth_agent.py <socket> <cmd> [json-arguments]\n'
                 '       smth_agent.py hidden [--size WxH] [--scale S] [--view] <program> [args...]')
    with connect(sys.argv[1]) as app:
        try:
            print(json.dumps(app.call(sys.argv[2], **(json.loads(sys.argv[3]) if len(sys.argv) > 3 else {})), indent=1, ensure_ascii=False))
        except AgentError as e:
            print(json.dumps(e.reply, indent=1, ensure_ascii=False))
            sys.exit(1)
