#!/bin/sh
# Runs a command in a headless GNOME Shell of its own: a test session with its own D-Bus
# session bus, its own Wayland display and settings that live in memory. Nothing in it
# reaches the desktop it is started from: no window shows there, the pointer the
# drive-*.py scripts move is this shell's, and nothing is written to the real settings
# (`GSETTINGS_BACKEND=memory`, a throwaway `XDG_CONFIG_HOME`).
#
#   demos/scripts/headless.sh [-s WIDTHxHEIGHT] command [arguments...]
#
#   demos/scripts/headless.sh cargo test --workspace
#   demos/scripts/headless.sh env SMTH_MAIL=- target/release/mail
#   demos/scripts/headless.sh demos/scripts/drive-gallery.py target/release/gallery
#
# The tests, the tours, the benchmarks and the drive-*.py scripts are run through this
# (the scripts refuse to run anywhere else: `SMTH_TEST_SESSION` is how they know). The
# exit status is the command's. The shell is stopped when the command ends, however it
# ends. What the bus and the services it starts print is kept out of the command's
# output.
size=1280x800
if [ "$1" = "-s" ]; then
    size=$2
    shift 2
fi
if [ $# -eq 0 ]; then
    echo "usage: $0 [-s WIDTHxHEIGHT] command [arguments...]" >&2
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
export SMTH_HEADLESS_NAME="$name" SMTH_HEADLESS_SIZE="$size" SMTH_HEADLESS_TMP="$tmp"
mkdir -p "$XDG_CONFIG_HOME"
# (A bus that fails to start is tried again: it happens when many start at once.)
tries=0
while :; do
    dbus-run-session -- sh -c '
        gnome-shell --headless --wayland --no-x11 --virtual-monitor "$SMTH_HEADLESS_SIZE" --wayland-display "$SMTH_HEADLESS_NAME" > "$SMTH_HEADLESS_TMP/shell.log" 2>&1 &
        shell=$!
        trap "kill $shell 2>/dev/null; wait $shell 2>/dev/null; rm -f \"$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME\" \"$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME.lock\"" EXIT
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
