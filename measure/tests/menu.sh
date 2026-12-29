#!/bin/bash
# Tests yurt-desktop and yurt-menu with fake labwc and iwctl.
set -u
B=$(cd "$(dirname "$0")/.." && pwd)/overlay/usr/local/bin; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; H=0
check(){ if grep -qF -- "$2" <<<"$1"; then echo "ok: $3"; else echo "FAIL: $3 (expected: $2)"; echo "$1" | tail -5; H=1; fi; }
fake(){ cat > "$T/bin/$1"; chmod +x "$T/bin/$1"; }
menu(){ PATH=$T/bin:$PATH YURT_NET=$T/net YURT_OUT=$T TERM=dumb timeout 40 "$B/yurt-menu" 2>&1; }
export HOME=$T XDG_RUNTIME_DIR=$T/run CALLS=$T/calls; mkdir "$T/bin" "$T/run"
fake sudo <<'X'
#!/bin/bash
[ "$1" = yurt-measure ] && exec "$@"
exit 0
X
fake pkill <<<$'#!/bin/bash\nexit 1'; fake curl <<<$'#!/bin/bash\nexit 0'
fake labwc <<'X'
#!/bin/bash
echo "call ${WLR_RENDERER:-gpu}" >> "$CALLS"; [ "${WLR_RENDERER:-}" = pixman ]
X
PATH=$T/bin:$PATH "$B/yurt-desktop"
check "$(head -1 "$CALLS")" "call gpu" "graphics card first"; check "$(cat "$CALLS")" "call pixman" "then the CPU"; check "$(cat "$T/run/renderer")" "CPU" "renderer recorded"
# wlroots waits 10 s for a card before it gives up, so a slow failure must count as one too
fake labwc <<<$'#!/bin/bash\nsleep 6; exit 1'; fake yurt-measure <<<$'#!/bin/bash\necho MEASURED'; fake yurt-menu <<<$'#!/bin/bash\necho MENU'
c=$(PATH=$T/bin:$PATH YURT_WAIT=0 timeout 30 "$B/yurt-desktop" 2>&1); check "$(cat "$T/run/measure.txt")" MEASURED "measures without a desktop"; check "$c" MENU "menu on the text console"; check "$(cat "$T/run/renderer")" "text console" "text console recorded"
check "$(printf '1\n\n0\n' | menu)" "No Wi-Fi card found" "message without a card"
mkdir -p "$T/net/wlan0/wireless"
fake iwctl <<<$'#!/bin/bash\nexit 1'; check "$(printf '1\n\n0\n' | menu)" "Could not reach the Wi-Fi service" "message when the service refuses"
fake iwctl <<'X'
#!/bin/bash
case "$*" in
  *get-networks*) printf '      Available networks\n-----\n      Network name        Security     Signal\n-----\n\e[90m  > \e[0m  Home net 2          psk          ****\n      Cafe                open         ***\e[1;90m*\e[0m\n';;
  *connect*) echo "$*" >> "$CALLS"; [[ $* = *goodpass* || $* = *Cafe* ]];;
esac
X
c=$(printf '1\n1\nbadpass1\n\n0\n' | menu); check "$c" "1  Home net 2" "networks are numbered"; check "$c" "2  Cafe" "second network"; check "$c" "Could not connect" "message for a wrong password"
if grep -qF badpass1 <<<"$c"; then echo "FAIL: password shown"; H=1; else echo "ok: password not shown"; fi
c=$(printf '1\n1\ngoodpass\n\n0\n' | menu); check "$c" "Connected, the internet works" "connects"; check "$(cat "$CALLS")" "connect Home net 2" "right network name"
check "$(printf '1\n2\n\n\n0\n' | menu)" "Connected" "open network without a password"
fake google-chrome-stable <<'X'
#!/bin/bash
echo "chrome $*" >> "$CALLS"; echo "a chrome message" >&2
X
printf '2\n\n6\n\n0\n' | menu >/dev/null; sleep 1
check "$(grep chrome "$CALLS" | head -1)" "--enable-features=AcceleratedVideoDecodeLinuxGL" "Chrome with graphics card decoding"
check "$(grep chrome "$CALLS" | tail -1)" "--disable-accelerated-video-decode" "Chrome with CPU decoding"
check "$(cat "$T/chrome-gpu.txt")" "a chrome message" "log of the first mode"; check "$(cat "$T/chrome-cpu.txt")" "a chrome message" "log of the second mode"
if grep -q '  7  ' <<<"$(printf '0\n' | menu)"; then echo "FAIL: remote option shown without the tool"; H=1; else echo "ok: no remote option in normal images"; fi
fake yurt-remote <<<$'#!/bin/bash\necho REMOTE'; check "$(printf '7\n\n0\n' | menu)" REMOTE "remote option in developer images"
for n in 0 9 abc; do check "$(printf '1\n%s\n\n0\n' "$n" | menu)" "not in the list" "bad number: $n"; done
exit $H
