#!/bin/bash
# Do minimised apps sleep, and only the right ones? Boots a copy of the image in QEMU with a few test apps.
# Usage (root): sleep.sh image.img [shell program to test] [work directory]
set -u
I=${1:?Usage: sleep.sh image.img}; T=${3:-$(mktemp -d)}; mkdir -p "$T/m"; H=0; Q=
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img")
trap '[ -z "$Q" ] || kill $Q 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
mount "$L" "$T/m" || exit 1
[ -z "${2:-}" ] || install -m755 "$2" "$T/m/usr/bin/yurt-shell"
install -m755 "$(dirname "$0")/../overlay/usr/local/bin/yurt-desktop" "$T/m/usr/local/bin/"
install -m644 "$(dirname "$0")/../overlay/usr/lib/systemd/user/yurt-shell.service" "$T/m/usr/lib/systemd/user/"
app(){ printf '[Desktop Entry]\nType=Application\nName=%s\nExec=foot --app-id=%s sh -c "%s"\n' "$1" "$1" "$2" > "$T/m/usr/share/applications/$1.desktop"; }
app quiet-one "(head -c 450M /dev/zero; sleep 9999) | tail -c 450M"; app busy "while :; do :; done"; app loud "while :; do pw-play --volume 0.01 /usr/share/yurt/sound.wav; done"; app keep "sleep 9999"; app writes "while :; do dd if=/dev/zero of=/home/yurt/w bs=1M count=5 conv=fsync; sleep 5; done"
# "mover" leaves its scope for its own, as Chrome does; "parent" opens another app that stays visible
for a in mover child; do mkdir -p "$T/m/opt/$a"; cp "$T/m/usr/bin/foot" "$T/m/opt/$a/$a"; done
cat > "$T/m/opt/mover/start" <<'G'
#!/bin/bash
sleep 9999 & exec systemd-run --user --scope --quiet --slice=app.slice --unit=app-com.example.Other-$$.scope /opt/mover/mover --app-id=mover sleep 9999
G
chmod 755 "$T/m/opt/mover/start"; app mover -; sed -i 's|^Exec=.*|Exec=/opt/mover/start|' "$T/m/usr/share/applications/mover.desktop"
app child "sleep 9999"; sed -i 's|^Exec=foot|Exec=/opt/child/child|' "$T/m/usr/share/applications/child.desktop"
app parent "/opt/child/child --app-id=child sleep 9999"
C=$T/m/home/yurt/.config; mkdir -p "$C/yurt"; echo 'awake = keep' > "$C/yurt/shell.conf"
sed -i "s|</labwc_config>|<windowRules>$(for a in quiet-one busy loud keep writes mover parent; do echo -n "<windowRule identifier=\"$a\"><action name=\"Iconify\"/></windowRule>"; done)</windowRules></labwc_config>|" "$C/labwc/rc.xml"
sed -i '/USB system notes/,$d' "$C/labwc/autostart"
# the desktop must run once, without a restart; if it ends early, say why
mv "$T/m/usr/local/bin/yurt-desktop" "$T/m/usr/local/bin/yurt-desktop.real"
cat > "$T/m/usr/local/bin/yurt-desktop" <<'G'
#!/bin/bash
echo "desktop starts $(cut -d. -f1 /proc/uptime)" >> /yurt/desktop.txt; yurt-desktop.real; c=$?
{ echo "desktop ended with $c $(cut -d. -f1 /proc/uptime)"; tail -n 15 ~/labwc.log; free -m; sudo dmesg | tail -n 25; sudo journalctl -b --no-pager | tail -n 60; } >> /yurt/desktop.txt; sync; exit $c
G
chmod 755 "$T/m/usr/local/bin/yurt-desktop"
cat > "$T/m/usr/local/bin/sleep-test" <<'G'
#!/bin/bash
O=/yurt/sleep.txt; A=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice
state(){ for a in "$@"; do g=$(ls -d $A/app-yurt-${a/-/?x2d}-*.scope 2>/dev/null | head -1); echo "x$S $a $(cat "$g/cgroup.freeze" 2>/dev/null || echo missing) $(awk '/^anon /{a=$2}/^zswapped /{z=$2}END{print int(a/1048576), int(z/1048576)}' "$g/memory.stat" 2>/dev/null)" >> $O; done; sync; }
other(){ echo "x$S mover $(cat $A/app-com.example.Other-*.scope/cgroup.freeze)" >> $O; sync; }
say(){ echo "$@" >> $O; sync; }
sleep 5; for a in quiet-one busy loud keep writes mover parent; do yurt-shell start $a; sleep 1; done; sleep 15; S=-early; state quiet-one busy loud keep writes parent; other
# the wheel over an app: only that app gets quieter
main=$(wpctl get-volume @DEFAULT_AUDIO_SINK@); V=no; for _ in 1 2 3 4 5 6; do yurt-shell volume app loud down && { V=yes; break; }; sleep .7; done
say "app-volume $V $(yurt-shell volume app keep down 2>/dev/null && echo wrong || echo silent) $([ "$main" = "$(wpctl get-volume @DEFAULT_AUDIO_SINK@)" ] && echo same || echo changed) $(wpctl status | grep -A30 Streams | tr '\n' ' ')"
sleep 100; S=-late; state quiet-one busy loud keep writes parent; other
/opt/mover/mover --app-id=second sleep 60 & for _ in $(seq 30); do [ "$(cat $A/app-com.example.Other-*.scope/cgroup.freeze)" = 0 ] && break; sleep 1; done; S=-called; other
for a in busy loud keep writes parent; do systemctl --user stop "app-yurt-$a-*"; done; pkill mover; pkill child; sleep 3; say ready # only quiet-one is left for Alt+Tab
for _ in $(seq 40); do [ "$(cat $A/app-yurt-quiet*/cgroup.freeze)" = 0 ] && { say woke; break; }; sleep 1; done
sleep 20 # the last Alt+Tab must not reach the next window
sed -i d ~/.config/yurt/shell.conf; systemctl --user restart yurt-shell; yurt-shell start keep; say restarted
for _ in $(seq 180); do [ "$(cat $A/app-yurt-keep*/cgroup.freeze)" = 1 ] && break; sleep 1; done; S=-end; state keep; say off; sudo poweroff
G
chmod 755 "$T/m/usr/local/bin/sleep-test"; echo 'sleep-test >/tmp/sleep.log 2>&1 &' >> "$C/labwc/autostart"; chown -R 1000:1000 "$C"
umount "$T/m"; losetup -d "$L"; L=; rm -f "$T/mon"
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 1100 -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -device virtio-vga,xres=1280,yres=720 -display none -nic none -device intel-hda -audiodev none,id=snd -device hda-duplex,audiodev=snd -monitor unix:"$T/mon",server,nowait & Q=$!
got(){ mcopy -n -i "$T/usb.img@@$((66*1048576))" ::sleep.txt - 2>/dev/null | grep "$1"; }
until_(){ for ((i=0;i<$2;i++)); do got "$1" >/dev/null && return; kill -0 $Q 2>/dev/null || return; sleep 2; done; }
until_ ready 180; for _ in 1 2 3; do python3 -c 'import socket,sys,time;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.3);s.sendall(b"sendkey alt-tab\n");time.sleep(1)' "$T/mon"; got woke >/dev/null && break; sleep 4; done
until_ ^off 200; from=$SECONDS; for ((i=0;i<40;i++)); do kill -0 $Q 2>/dev/null || break; sleep 1; done
mcopy -n -i "$T/usb.img@@$((66*1048576))" ::sleep.txt ::desktop.txt "$T/" 2>/dev/null; cat "$T/sleep.txt"
st(){ awk -v a="$1" -v b="$2" '$1~a"$" && $2==b{print $3; exit}' "$T/sleep.txt"; }
for a in quiet-one busy loud keep writes mover parent; do check "$a is awake at first" "$(st early $a)" 0; done
check "the volume of one app changes alone" "$(awk '/^app-volume/{print $2,$3,$4}' "$T/sleep.txt")" "yes silent same"
check "a quiet app sleeps" "$(st late quiet-one)" 1
check "an app that moved to its own scope sleeps" "$(st late mover)" 1
for a in busy loud keep writes parent; do check "$a stays awake" "$(st late $a)" 0; done
check "a second copy wakes the first" "$(st called mover)" 0
check "memory of the sleeping app is compressed" "$(awk '$1~/late$/&&$2=="quiet-one"{print ($4<200)?"yes":"no: " $4 " MB"}' "$T/sleep.txt")" yes
check "it wakes when its window comes back" "$(grep -c woke "$T/sleep.txt")" 1
check "an app that may sleep again does" "$(st end keep)" 1
check "sleeping apps do not delay the shutdown (took $((SECONDS-from)) s)" "$(kill -0 $Q 2>/dev/null && echo no || echo yes)" yes
check "the desktop started once" "$(grep -c "desktop starts" "$T/desktop.txt")" 1
exit $H
