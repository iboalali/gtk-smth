# The core of a private headless GNOME Shell session: the shell on a bus of the session's
# own, with its own Wayland display, and a command run in it. Shared by
# demos/scripts/headless.sh (the tests: it runs this inside dbus-run-session) and
# gtk-smth-mcp's hidden sessions (built into the binary: it runs this with a bus of its
# own). Run with sh:
#
#   sh session.sh command [arguments...]
#
# Set by the caller:
#
#   SMTH_HEADLESS_NAME   the Wayland display's name; also the session's mark: every
#                        process of the session has it in its environment
#   SMTH_HEADLESS_SIZE   the virtual monitor, WIDTHxHEIGHT; empty: none (a viewer makes one)
#   SMTH_HEADLESS_TMP    a private directory for the logs (and the bus)
#   SMTH_HEADLESS_X11    non-empty: Xwayland too, and the command gets its X display
#   SMTH_HEADLESS_BUS    "own": a D-Bus session bus of its own, in SMTH_HEADLESS_TMP;
#                        else the caller's (dbus-run-session's)
#   SMTH_HEADLESS_CLEAN  non-empty: a signal ends the session at once, and at the end
#                        every process still marked with the session's name is stopped,
#                        and SMTH_HEADLESS_TMP and the agent's socket (GTK_SMTH_AGENT, a
#                        path; only if it is a socket) are removed
#   SMTH_HEADLESS_VIEW   a viewer to start (mutter-devkit): it shows the session in a
#                        window on the Wayland display SMTH_HEADLESS_VIEW_DISPLAY, and its
#                        window gives the session its monitor
#   SMTH_HEADLESS_WHO    the name in messages (headless.sh)
#
# The command's output and errors go to file descriptors 3 and 4 as headless.sh passes
# them (the caller's own), in a hidden session (SMTH_HEADLESS_CLEAN) to this script's. The shell runs in its
# unsafe mode (`--unsafe-mode`): it then answers its restricted D-Bus calls for any client
# of its own bus, which only this session's processes reach. The exit status is the
# command's; 125 when the session didn't come up.
who=${SMTH_HEADLESS_WHO:-headless.sh}
if [ -n "$SMTH_HEADLESS_CLEAN" ] || [ ! -e /proc/$$/fd/3 ] || [ ! -e /proc/$$/fd/4 ]; then
    exec 3>&1 4>&2
fi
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
# (Every process of this user that has the session's mark, but this shell.)
marked() {
    for p in /proc/[0-9]*; do
        pid=${p#/proc/}
        if [ "$pid" != $$ ] && [ -O "$p" ] && grep -qzxF "SMTH_HEADLESS_NAME=$SMTH_HEADLESS_NAME" "$p/environ" 2>/dev/null; then
            echo "$pid"
        fi
    done
}
command=
shell=
bus=
view=
stop() {
    # (Not cut short by another signal: a process killed with many threads sends the
    # parent-death signal once per thread it passes the session on to.)
    trap "" INT TERM HUP
    if [ -n "$command" ]; then
        kill $command 2>/dev/null
        n=0
        while kill -0 $command 2>/dev/null && [ $n -lt 30 ]; do
            sleep 0.1
            n=$((n + 1))
        done
        kill -9 $command 2>/dev/null
    fi
    if [ -n "$view" ]; then
        kill $view 2>/dev/null
    fi
    if [ -n "$shell" ]; then
        xwayland=$(pgrep -P $shell -x Xwayland)
        kill $shell 2>/dev/null
        wait $shell 2>/dev/null
        if [ -n "$xwayland" ]; then
            kill $xwayland 2>/dev/null
        fi
    fi
    rm -f "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME" "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME.lock"
    # (The shell leaves its X displays behind when it is stopped.)
    if [ -n "$SMTH_HEADLESS_X11" ] && [ -n "$shell" ]; then
        for d in $(displays); do
            rm -f "/tmp/.X$d-lock" "/tmp/.X11-unix/X$d"
        done
        for f in $(authority); do
            rm -f "$XDG_RUNTIME_DIR/$f"
        done
    fi
    if [ -n "$bus" ]; then
        kill $bus 2>/dev/null
        wait $bus 2>/dev/null
    fi
    if [ -n "$SMTH_HEADLESS_CLEAN" ]; then
        # (What the bus started for the session, and anything the command left running.)
        left=$(marked)
        if [ -n "$left" ]; then
            kill $left 2>/dev/null
            sleep 0.3
            left=$(marked)
            if [ -n "$left" ]; then
                kill -9 $left 2>/dev/null
            fi
        fi
        # (A file system mounted inside (the session's runtime directory may be there),
        # by a document portal that was killed.)
        grep -oF " $SMTH_HEADLESS_TMP/" /proc/self/mountinfo > /dev/null &&
            sed -n "s|^[^ ]* [^ ]* [^ ]* [^ ]* \($SMTH_HEADLESS_TMP/[^ ]*\) .*|\1|p" /proc/self/mountinfo |
            while read -r point; do
                fusermount3 -u -z "$point" 2>/dev/null || fusermount -u -z "$point" 2>/dev/null
            done
        rm -rf "$SMTH_HEADLESS_TMP"
        # (The agent's socket, which a stopped app leaves: only a socket, never a file
        # that happens to be at that path.)
        case $GTK_SMTH_AGENT in
            /*) if [ -S "${GTK_SMTH_AGENT%%,*}" ]; then rm -f "${GTK_SMTH_AGENT%%,*}"; fi ;;
        esac
    fi
}
trap stop EXIT
trap "exit 130" INT TERM HUP
up() {
    echo "$who: $1" >&4
    tail -5 "$SMTH_HEADLESS_TMP/${2:-shell}.log" >&4
    exit 125
}
if [ "$SMTH_HEADLESS_BUS" = own ]; then
    dbus-daemon --session --nofork --nopidfile --address="unix:path=$SMTH_HEADLESS_TMP/bus" > "$SMTH_HEADLESS_TMP/bus.log" 2>&1 &
    bus=$!
    export DBUS_SESSION_BUS_ADDRESS="unix:path=$SMTH_HEADLESS_TMP/bus"
    n=0
    while [ ! -S "$SMTH_HEADLESS_TMP/bus" ]; do
        n=$((n + 1))
        if [ $n -gt 100 ] || ! kill -0 $bus 2>/dev/null; then
            up "the bus did not come up" bus
        fi
        sleep 0.05
    done
fi
ls -A "$XDG_RUNTIME_DIR" | grep "^\.mutter-Xwaylandauth\." > "$SMTH_HEADLESS_TMP/authority"
no_x11=--no-x11
if [ -n "$SMTH_HEADLESS_X11" ]; then
    no_x11=
fi
monitor=
if [ -n "$SMTH_HEADLESS_SIZE" ]; then
    monitor="--virtual-monitor $SMTH_HEADLESS_SIZE"
fi
gnome-shell --headless --unsafe-mode --wayland $no_x11 $monitor --wayland-display "$SMTH_HEADLESS_NAME" > "$SMTH_HEADLESS_TMP/shell.log" 2>&1 &
shell=$!
n=0
while [ ! -S "$XDG_RUNTIME_DIR/$SMTH_HEADLESS_NAME" ]; do
    n=$((n + 1))
    if [ $n -gt 150 ] || ! kill -0 $shell 2>/dev/null; then
        up "the shell did not come up"
    fi
    sleep 0.1
done
sleep 0.5
if [ -n "$SMTH_HEADLESS_VIEW" ]; then
    WAYLAND_DISPLAY="$SMTH_HEADLESS_VIEW_DISPLAY" "$SMTH_HEADLESS_VIEW" > "$SMTH_HEADLESS_TMP/view.log" 2>&1 &
    view=$!
    # (Its window gives the session its monitor; the command's windows go there.)
    n=0
    until gdbus call --session --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig --method org.gnome.Mutter.DisplayConfig.GetCurrentState 2>/dev/null | grep -q ", \[(("; do
        n=$((n + 1))
        if [ $n -gt 150 ] || ! kill -0 $view 2>/dev/null; then
            up "the viewer did not show the session" view
        fi
        sleep 0.1
    done
fi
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
            up "the shell has no X display"
        fi
        sleep 0.1
    done
    export DISPLAY=":$display" XAUTHORITY="$XDG_RUNTIME_DIR/$auth" GDK_BACKEND=x11
fi
export WAYLAND_DISPLAY="$SMTH_HEADLESS_NAME" SMTH_TEST_SESSION="$SMTH_HEADLESS_NAME"
if [ -n "$SMTH_HEADLESS_CLEAN" ]; then
    # (In the background, so a signal stops the session at once; the standard input
    # stays the caller's.)
    exec 6<&0
    "$@" <&6 >&3 2>&4 6<&- &
    command=$!
    wait $command
    status=$?
    command=
    exit $status
fi
"$@" >&3 2>&4
