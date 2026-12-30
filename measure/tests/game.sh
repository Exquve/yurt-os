#!/bin/bash
# In QEMU: the user adds a module without a password, takes a screenshot, and a game in full screen lets other apps sleep.
# Needs internet; a proxy on this computer in http_proxy is used. Usage (root): game.sh image.img [shell program] [work directory]
set -u
I=${1:?Usage: game.sh image.img}; T=${3:-$(mktemp -d)}; mkdir -p "$T/m"; H=0; Q=; B=$(cd "$(dirname "$0")/.." && pwd)
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img")
trap '[ -z "$Q" ] || kill $Q 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
mount "$L" "$T/m" || exit 1; M=$T/m
[ -z "${2:-}" ] || install -m755 "$2" "$M/usr/bin/yurt-shell"
tar -C "$B/overlay" --owner=0 --group=0 --mode=u+w,go-w -c usr | tar -C "$M" --no-overwrite-dir -x
P=${http_proxy:-${HTTP_PROXY:-}}; [ -z "$P" ] || echo "Acquire::http::Proxy \"$(sed 's/127\.0\.0\.1\|localhost/10.0.2.2/' <<< "$P")\";" > "$M/etc/apt/apt.conf.d/99test"
printf '[Match]\nName=en*\n[Network]\nDHCP=yes\n' > "$M/etc/systemd/network/99-test.network"
app(){ printf '[Desktop Entry]\nType=Application\nName=%s\nExec=foot --app-id=%s %s\n%s\n' "$1" "$1" "$2" "${3:-}" > "$M/usr/share/applications/$1.desktop"; }
app other "sleep 9999"; app racer "--fullscreen sleep 9999" "Categories=Game;"; app film "--fullscreen sleep 9999" "Categories=AudioVideo;"
C=$M/home/yurt/.config; sed -i '/USB system notes/,$d' "$C/labwc/autostart"; echo 'sleep-test >/tmp/test.log 2>&1 &' >> "$C/labwc/autostart"; chown -R 1000:1000 "$C"
cat > "$M/usr/local/bin/sleep-test" <<'G'
#!/bin/bash
O=/yurt/game.txt; A=/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/app.slice; say(){ echo "$@" >> $O; sync; }
frozen(){ cat $A/app-yurt-$1-*.scope/cgroup.freeze; }
sleep 5; systemctl start --no-ask-password yurt-module@add-nothing.service; say "unknown $?"
systemctl start --no-ask-password systemd-timesyncd.service; say "otherunit $?"
systemctl start --no-ask-password yurt-module@add-screenshots.service; say "add $? $(cat /run/yurt/module)"
yurt-shell screenshot; say "shot $(ls ~/Pictures/Screenshots | grep -c png) $(head -c 4 ~/Pictures/Screenshots/*.png | tail -c 3)"; wl-paste -l | grep -q image/png; say "paste $?"
cp ~/Pictures/Screenshots/*.png /yurt/shot.png
sudo mkdir -p /var/lib/yurt/modules; sudo touch /var/lib/yurt/modules/game # its packages are tested in modules.sh
yurt-shell start other; sleep 3; yurt-shell start film; sleep 95; say "film $(frozen other)"; systemctl --user stop 'app-yurt-film-*'
yurt-shell start racer; for _ in $(seq 150); do [ "$(frozen other)" = 1 ] && break; sleep 1; done; say "game $(frozen other) $(frozen racer)"
systemctl --user stop 'app-yurt-racer-*'; sleep 5; say "after $(frozen other)"
systemctl start --no-ask-password yurt-module@remove-screenshots.service; say "remove $? $(command -v grim)"; say off; sudo poweroff
G
chmod 755 "$M/usr/local/bin/sleep-test"; umount "$M"; losetup -d "$L"; L=
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 1500 -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -device virtio-vga,xres=1280,yres=720 -display none -nic user,model=e1000e & Q=$!
for ((i=0;i<270;i++)); do kill -0 $Q 2>/dev/null || break; sleep 2; done
rm -f "$T/game.txt" "$T/shot.png"; mcopy -n -i "$T/usb.img@@$((66*1048576))" ::game.txt ::shot.png "$T/" 2>/dev/null; R=$(cat "$T/game.txt"); echo "$R"
is(){ sed -n "s/^$1 //p" <<< "$R" | tr -d '\r'; }
check "an unknown module is refused" "$([ "$(is unknown)" != 0 ] && echo yes)" yes
check "the rule does not open other services" "$([ "$(is otherunit)" != 0 ] && echo yes)" yes
check "a module is added without a password" "$(is add)" "0 screenshots done"
check "a screenshot is saved" "$(is shot)" "1 PNG"; check "and can be pasted" "$(is paste)" 0
check "a film in full screen lets other apps run" "$(is film)" 0
check "a game lets other apps sleep, not itself" "$(is game)" "1 0"; check "they wake after the game" "$(is after)" 0
check "the module is removed" "$(is remove)" "0 "
exit $H
