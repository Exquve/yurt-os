#!/bin/bash
# Runs the shell in an invisible labwc session and checks it from outside.
# Usage: tests.sh [program]. Needs labwc, foot, wlrctl, wtype, libnotify-bin and dbus. Pictures: SHOTS=directory (needs grim).
[ -n "${INSIDE:-}" ] || { INSIDE=1 exec dbus-run-session "$0" "$(realpath "${1:-$(dirname "$0")/target/release/yurt-shell}")" 2> >(grep -v dbus-daemon >&2); }
T=$(mktemp -d); H=0; mkdir -m 700 "$T/run"
export LC_ALL=C.UTF-8 HOME=$T XDG_CONFIG_HOME=$T/.config XDG_RUNTIME_DIR=$T/run WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
check(){ if [ "$1" "$2" "$3" ]; then echo "ok: $4"; else echo "FAIL: $4 ($1 $2 $3)"; H=1; fi; }
shot(){ [ -z "${SHOTS:-}" ] || grim "$SHOTS/$1.png"; }
point(){ wlrctl pointer move -9000 -9000; wlrctl pointer move "$1" "$2"; }
labwc >"$T/labwc.log" 2>&1 & L=$!; trap 'kill $P $L 2>/dev/null; wait 2>/dev/null; rm -rf "$T"' EXIT
for _ in $(seq 50); do W=$(ls "$T/run" | grep -m1 -x 'wayland-[0-9]*') && break; sleep .1; done; export WAYLAND_DISPLAY=$W
"$1" 2>"$T/shell.log" & P=$!; sleep 1
ticks(){ awk '{print $14+$15}' "/proc/$P/stat"; }
check "$(ls "$T/run" | grep -c yurt-shell.sock)" = 1 "listens for volume and brightness keys"
foot sleep 60 >/dev/null 2>&1 & sleep .8; shot app
"$1" volume up 2>/dev/null; "$1" light up 2>/dev/null; kill -0 $P; check $? = 0 "survives missing sound and brightness"
timeout 5 notify-send -w -t 700 Title "Body <b>bold</b>"; check $? = 0 "a notification closes by itself"
notify-send -w -A default=Open Title Body > "$T/action" & N=$!; sleep .8; shot note
point 640 678; wlrctl pointer click left; timeout 3 tail --pid=$N -f /dev/null; check "$(cat "$T/action")" = default "clicking a notification opens its app"
head -c 200000 /dev/urandom | base64 -w0 | head -c 100000 | xargs -0 -n1 notify-send X 2>/dev/null; notify-send -t 1 " " ""; sleep .5; kill -0 $P; check $? = 0 "survives a huge and an empty notification"
key(){ wtype -s 300 "$@"; sleep .5; }
"$1" open menu; sleep .6; shot menu; key foot -s 300 -k Return; sleep .6; check "$(wlrctl toplevel list | grep -c foot)" = 2 "the menu finds and starts an app"
mkdir -p "$T/Kept"; "$1" open menu; sleep .6; key kept -s 500 -k Return; sleep .8; check "$(wlrctl toplevel list | grep -c -i files)" = 1 "the menu finds and opens a folder"; pkill -f "^$1 files $T/Kept"
"$1" open control; sleep .8; shot control; key -k Escape
"$1" open day; sleep .8; shot day; key -k Escape; sleep .5
for PY in python3 /usr/bin/python3 /usr/bin/python3.12; do "$PY" -c 'import dbus, gi' 2>/dev/null && break; PY=; done
if [ -n "$PY" ]; then # a pretend player; the places are those of the 1280x720 screen of these tests
  mkdir -p "$T/Music"; "$PY" "$(dirname "$0")/tests/player.py" "" "file://$T/Music/a%20song.mp3" > "$T/player" & N=$!; sleep 1.5
  "$1" open day; sleep .8; shot music; key -k space; key -k Right; "$1" open day; sleep .8; kill $N
  check "$(tr '\n' ' ' < "$T/player")" = "CALL PlayPause CALL Next " "the player that grows out of the bar works"; sleep .5
fi
mkdir -p "$T"/{A,B}; echo one > "$T/A/x.txt"; echo old > "$T/B/x.txt"; "$1" files "$T/A" 2>>"$T/shell.log" & F=$!; sleep 1; shot files
key -k Right -s 100 -M ctrl c -m ctrl -s 100 -k BackSpace -s 200 -k Escape; kill -0 $F; check $? = 0 "files: moves about with the keys"; kill $F
"$1" files "$T/A" 2>>"$T/shell.log" & F=$!; sleep 1; key -k Right -k F2 -s 100 new -k Return; check "$(ls "$T/A")" = new.txt "files: a new name keeps the ending"
key -k Delete; check "$(ls "$T/A")$(ls "$T/.local/share/Trash/files")" = new.txt "files: Delete moves to the trash"; kill $F
"$1" files "$T/B" 2>>"$T/shell.log" & F=$!; sleep 1; key -M ctrl 3 -m ctrl; shot list; check "$(grep -c '^files = list' "$T/.config/yurt/shell.conf")" = 1 "files: the list is remembered"; kill $F
printf 'one\r\ntwo\r\n' > "$T/B/t.txt"; "$1" text "$T/B/t.txt" 2>>"$T/shell.log" & F=$!; sleep 1; key -k End -s 100 "ş!" -s 100 -M ctrl s -m ctrl; shot text
printf 'oneş!\r\ntwo\r\n' | cmp -s - "$T/B/t.txt"; check $? = 0 "text: saves what was typed and keeps the line endings"
key lost -s 200; sleep 4.5; kill -9 $F; "$1" text "$T/B/t.txt" 2>>"$T/shell.log" & F=$!; sleep 1; key -M ctrl s -m ctrl; check "$(grep -c lost "$T/B/t.txt")" = 1 "text: unsaved words come back after a crash"
quiet(){ local a b; a=$(awk '{print $14+$15}' /proc/$F/stat); sleep 2; b=$(awk '{print $14+$15}' /proc/$F/stat); echo $((b - a)); }
check "$(awk '/VmRSS/{print $2}' /proc/$F/status)" -lt 25600 "text: under 25 MB"; check "$(quiet)" -le 1 "text: does nothing while nothing changes"; kill $F
"$1" view "$(dirname "$0")/../measure/overlay/usr/share/yurt/wallpaper.png" 2>>"$T/shell.log" & F=$!; sleep 2; shot view; key -k plus; check "$(quiet)" -le 1 "viewer: does nothing while nothing changes"; kill $F
"$1" store 2>>"$T/shell.log" & F=$!; sleep 2.5; shot store; kill -0 $F; check $? = 0 "get apps opens"
key k -s 200 rita -s 400; rm -f "${XDG_CACHE_HOME:-$HOME/.cache}"/yurt/store/*org.kde.krita_locale*; point 380 148; wlrctl pointer click left; sleep 3; shot page; ls "${XDG_CACHE_HOME:-$HOME/.cache}"/yurt/store/*org.kde.krita_locale* >/dev/null 2>&1; check $? = 0 "get apps: a click fetches the page of the app"; key -k Right -s 100 -k Escape; kill -0 $F; check $? = 0 "get apps: the page of an app opens and closes"; check "$(quiet)" -le 1 "get apps: does nothing while nothing changes"; check "$(awk '/VmRSS/{print $2}' /proc/$F/status)" -lt 40000 "get apps: under 40 MB"; kill $F
"$1" tasks 2>>"$T/shell.log" & F=$!; sleep 2; shot tasks; kill -0 $F; check $? = 0 "tasks opens"; kill $F
"$1" settings 2>>"$T/shell.log" & F=$!; sleep 1.5; shot settings; kill -0 $F; check $? = 0 "settings opens"; kill $F; sleep .3
"$1" lock & K=$!; sleep 1; shot lock; key wrong -s 200 -k Return; sleep 2.5; kill -0 $K; check $? = 0 "a wrong password keeps the screen locked"
pkill -KILL -P $K; sleep 1; check "$(pgrep -c -P $K)" = 1 "a crashed lock screen comes back"; kill $K; pkill -P $K 2>/dev/null; pkill -f "^$1 lock-screen"; sleep .3
a=$(ticks); sleep 5; check $(($(ticks) - a)) -le 1 "does nothing while nothing changes"
check "$(awk '/VmRSS/{print $2}' "/proc/$P/status")" -lt 25600 "under 25 MB"
cat "$T/shell.log"; exit $H
