#!/bin/bash
# Does yurt-tidy give memory back, and does everything still work after it? Boots a copy of the image in QEMU.
# Usage (root): tidy.sh image.img [work directory]
set -u
I=${1:?Usage: tidy.sh image.img}; T=${2:-$(mktemp -d)}; mkdir -p "$T/m"; H=0; Q=; B=$(cd "$(dirname "$0")/.." && pwd)
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img")
trap '[ -z "$Q" ] || kill $Q 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
mount "$L" "$T/m" || exit 1
install -m755 "$B/overlay/usr/lib/yurt/yurt-tidy" "$T/m/usr/lib/yurt/"
C=$T/m/home/yurt/.config; sed -i '/USB system notes/,$d' "$C/labwc/autostart"
printf '[Desktop Entry]\nType=Application\nName=rest\nExec=foot --app-id=rest sh -c "(head -c 200M /dev/zero; sleep 9999) | tail -c 200M"\n' > "$T/m/usr/share/applications/rest.desktop"
cat > "$T/m/usr/local/bin/tidy-test" <<'G'
#!/bin/bash
O=/yurt/tidy.txt; A=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice; say(){ echo "$@" >> $O; sync; }
free(){ awk '/^MemTotal/{t=$2}/^MemAvailable/{a=$2}END{print int((t-a)/1024)}' /proc/meminfo; }
portal(){ busctl --user call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.DBus.Peer Ping >/dev/null 2>&1; echo $?; }
helpers(){ pgrep -f 'xdg-desktop-portal|pipewire-pulse|udisksd|polkitd|at-spi' | wc -l; }
sleep 45; say fresh $(free)
portal >/dev/null; systemctl --user start pipewire-pulse at-spi-dbus-bus; busctl call org.freedesktop.UDisks2 /org/freedesktop/UDisks2 org.freedesktop.DBus.Peer Ping; pkcheck --version
yurt-shell files & F=$!; sleep 4; kill $F; sleep 6; say used $(free) $(helpers)
sudo /usr/lib/yurt/yurt-tidy now > /tmp/t.log 2>&1; r=$?; sleep 2; say tidy $(free) $(helpers) $r;
sleep 30; say later $(free) $(helpers) # it must stay down
say again $(portal) $(systemctl --user start pipewire-pulse; pw-play --volume 0.01 /usr/share/yurt/sound.wav && echo 0) $(busctl call org.freedesktop.UDisks2 /org/freedesktop/UDisks2 org.freedesktop.DBus.Peer Ping; echo $?)
yurt-shell start rest; sleep 12; for g in $A/app-yurt-rest-*; do echo 1 > $g/cgroup.freeze; done; say app $(free)
sudo /usr/lib/yurt/yurt-tidy now; sleep 2; say app-tidy $(free) $(pgrep -f xdg-desktop-portal$ | wc -l)
for g in $A/app-yurt-rest-*; do echo 0 > $g/cgroup.freeze; done; say timer $(systemctl is-active yurt-tidy.timer); say failed $(systemctl --failed --no-legend | wc -l); say off; sudo poweroff
G
chmod 755 "$T/m/usr/local/bin/tidy-test"; echo 'tidy-test >/tmp/tidy.log 2>&1 &' >> "$C/labwc/autostart"
umount "$T/m"; losetup -d "$L"; L=
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 4096 -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -device virtio-vga,xres=1366,yres=768 -display none -nic none -device intel-hda -audiodev none,id=snd -device hda-duplex,audiodev=snd & Q=$!
got(){ mcopy -n -i "$T/usb.img@@$((66*1048576))" ::tidy.txt - 2>/dev/null; }
for ((i=0;i<150;i++)); do got | grep -q ^off && break; kill -0 $Q 2>/dev/null || break; sleep 2; done; got > "$T/tidy.txt"; cat "$T/tidy.txt"
v(){ awk -v a="$1" -v n="$2" '$1==a{print $n}' "$T/tidy.txt"; }
less(){ [ -n "$1" ] && [ -n "$2" ] && [ "$1" -le "$2" ] && echo yes || echo "no: $1 against $2 MB"; }
check "it runs without a fault" "$(v tidy 4)" 0
check "helpers nobody needs are gone" "$(v tidy 3)" 0
# on a fresh start only the helpers can go; what rests in the desktop itself shows after hours
check "at least 7 MB less" "$(less "$(v later 2)" $(($(v used 2) - 7)))" yes
check "it stays so" "$(less "$(v later 2)" $(($(v tidy 2) + 6)))" yes
check "helpers come back when asked" "$(v again 2)$(v again 3)$(v again 4)" 000
check "a sleeping app gives its memory back" "$(less "$(v app-tidy 2)" $(($(v app 2) - 120)))" yes
check "an open app keeps its helpers" "$(v app-tidy 3)" 1
check "the timer runs" "$(v timer 2)" active; check "no failed service" "$(v failed 2)" 0
exit $H
