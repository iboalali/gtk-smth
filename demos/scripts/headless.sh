#!/bin/sh
# Runs a command in a headless GNOME Shell of its own: a test session with its own D-Bus
# session bus, its own Wayland display and settings that live in memory. Nothing in it
# reaches the desktop it is started from: no window shows there, the pointer the
# drive-*.py scripts move is this shell's, and nothing is written to the real settings
# (`GSETTINGS_BACKEND=memory`, a throwaway `XDG_CONFIG_HOME`).
#
# The shell runs in its unsafe mode (`--unsafe-mode`): it then answers its restricted
# D-Bus calls for any client of its own bus. The agent's real input needs one of them,
# `org.gnome.Shell.Introspect`'s window ids, to record one window's screen cast stream.
# Only this shell's: the desktop's is never touched.
#
#   demos/scripts/headless.sh [-s WIDTHxHEIGHT] [-x] command [arguments...]
#
#   demos/scripts/headless.sh cargo test --workspace
#   demos/scripts/headless.sh env SMTH_MAIL=- target/release/mail
#   demos/scripts/headless.sh demos/scripts/drive-gallery.py target/release/gallery
#   demos/scripts/headless.sh -x demos/scripts/drive-board.py target/release/board out
#
# With -x the shell runs Xwayland too (by default it has none), and the command gets its
# X display (`DISPLAY`, `XAUTHORITY`) and `GDK_BACKEND=x11`: the apps it starts are X11
# clients of this shell, and the pointer the drive-*.py scripts move reaches them through
# Xwayland. It is a display of the shell's own, found by its lock file (the shell's
# process); the desktop's displays are never touched.
#
# The tests, the tours, the benchmarks and the drive-*.py scripts are run through this
# (the scripts refuse to run anywhere else: `SMTH_TEST_SESSION` is how they know). The
# exit status is the command's. The shell is stopped when the command ends, however it
# ends. What the bus and the services it starts print is kept out of the command's
# output.
size=1280x800
x11=
while :; do
    case $1 in
        -s) size=$2; shift 2 ;;
        -x) x11=1; shift ;;
        *) break ;;
    esac
done
if [ $# -eq 0 ]; then
    echo "usage: $0 [-s WIDTHxHEIGHT] [-x] command [arguments...]" >&2
    exit 2
fi
tmp=$(mktemp -d "${TMPDIR:-/tmp}/smth-headless.XXXXXX") || exit 1
# (Removed however this ends, an interrupt included.)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT TERM HUP
name="smth-test-$$"
# Nothing of the session this is started from: not its displays, not its settings.
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET
export GSETTINGS_BACKEND=memory
export XDG_CONFIG_HOME="$tmp/config"
export GDK_BACKEND=wayland
export SMTH_HEADLESS_NAME="$name" SMTH_HEADLESS_SIZE="$size" SMTH_HEADLESS_TMP="$tmp" SMTH_HEADLESS_X11="$x11"
mkdir -p "$XDG_CONFIG_HOME"
# (A bus that fails to start is tried again: it happens when many start at once.)
tries=0
while :; do
    dbus-run-session -- sh -c '
        # (The X displays the shell holds: each has a lock file with its process in it.
        # Its authority file for them is the one that is new.)
        displays() {
            for lock in /tmp/.X*-lock; do
                if [ "$(tr -d " " < "$lock" 2>/dev/null)" = "$shell" ]; then
                    d=${lock#/tmp/.X}
                    echo "${d%-lock}"
                fi
            done | sort -n
        }
        authority() {
            ls -A "$XDG_RUNTIME_DIR" | grep "^\.mutter-Xwaylandauth\." | grep -vxF -f "$SMTH_HEADLESS_TMP/authority"
        }
        ls -A "$XDG_RUNTIME_DIR" | grep "^\.mutter-Xwaylandauth\." > "$SMTH_HEADLESS_TMP/authority"
        no_x11=--no-x11
        if [ -n "$SMTH_HEADLESS_X11" ]; then
            no_x11=
        fi
        gnome-shell --headless --unsafe-mode --wayland $no_x11 --virtual-monitor "$SMTH_HEADLESS_SIZE" --wayland-display "$SMTH_HEADLESS_NAME" > "$SMTH_HEADLESS_TMP/shell.log" 2>&1 &
        shell=$!
        stop() {
            xwayland=$(pgrep -P $shell -x Xwayland)
            kill $shell 2>/dev/null
            wait $shell 2>/dev/null
            if [ -n "$xwayland" ]; then
                kill $xwayland 2>/dev/null
            fi
            rm -f "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME" "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME.lock"
            # (The shell leaves its X displays behind when it is stopped.)
            if [ -n "$SMTH_HEADLESS_X11" ]; then
                for d in $(displays); do
                    rm -f "/tmp/.X$d-lock" "/tmp/.X11-unix/X$d"
                done
                for f in $(authority); do
                    rm -f "$XDG_RUNTIME_DIR/$f"
                done
            fi
        }
        trap stop EXIT
        trap "exit 130" INT TERM HUP
        n=0
        while [ ! -S "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME" ]; do
            n=$((n + 1))
            if [ $n -gt 150 ] || ! kill -0 $shell 2>/dev/null; then
                echo "headless.sh: the shell did not come up" >&4
                tail -5 "$SMTH_HEADLESS_TMP/shell.log" >&4
                exit 125
            fi
            sleep 0.1
        done
        sleep 0.5
        if [ -n "$SMTH_HEADLESS_X11" ]; then
            # (Of its two displays the lower one is for clients, the other for its own
            # services. Xwayland itself starts when the first client connects.)
            n=0
            while :; do
                display=$(displays | head -1)
                auth=$(authority | head -1)
                if [ -n "$display" ] && [ -n "$auth" ]; then
                    break
                fi
                n=$((n + 1))
                if [ $n -gt 150 ]; then
                    echo "headless.sh: the shell has no X display" >&4
                    tail -5 "$SMTH_HEADLESS_TMP/shell.log" >&4
                    exit 125
                fi
                sleep 0.1
            done
            export DISPLAY=":$display" XAUTHORITY="$XDG_RUNTIME_DIR/$auth" GDK_BACKEND=x11
        fi
        export WAYLAND_DISPLAY="$SMTH_HEADLESS_NAME" SMTH_TEST_SESSION="$SMTH_HEADLESS_NAME"
        "$@" >&3 2>&4
    ' headless "$@" 3>&1 4>&2 > "$tmp/bus.log" 2>&1
    status=$?
    # (No bus at all: dbus-run-session says so and gives up.)
    if [ $status -ne 0 ] && grep -q "Failed to launch bus\|failed to exec" "$tmp/bus.log" 2>/dev/null; then
        status=125
    fi
    tries=$((tries + 1))
    if [ $status -ne 125 ] || [ $tries -ge 3 ]; then
        break
    fi
    echo "headless.sh: trying again" >&2
    sleep 1
done
exit $status
