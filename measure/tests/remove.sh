#!/bin/bash
# Is the computer as if an app had never been there, after it was installed, used and removed? Boots a copy of the image in QEMU.
# Usage (root): remove.sh image.img [work directory]; PROGRAM=yurt-shell tests that one instead
set -u
I=${1:?Usage: remove.sh image.img}; T=${2:-$(mktemp -d)}; mkdir -p "$T/m"; H=0; Q=
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img")
trap '[ -z "$Q" ] || kill $Q 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
mount "$L" "$T/m" || exit 1; [ -z "${PROGRAM:-}" ] || install -m755 "$PROGRAM" "$T/m/usr/bin/yurt-shell"
# an app that spreads its things, some under names that tell nothing, and a package that comes along
P=$T/p; rm -rf "$P"; mkdir -p "$P"/{app/DEBIAN,app/usr/bin,app/usr/share/applications,app/etc/test-app,lib/DEBIAN,lib/usr/share/test-lib}
printf 'Package: test-app\nVersion: 1\nArchitecture: all\nMaintainer: test <test@example.invalid>\nDepends: test-lib\nDescription: test\n' > "$P/app/DEBIAN/control"
printf 'Package: test-lib\nVersion: 1\nArchitecture: all\nMaintainer: test <test@example.invalid>\nDescription: test\n' > "$P/lib/DEBIAN/control"
echo a=1 > "$P/app/etc/test-app/conf"; echo /etc/test-app/conf > "$P/app/DEBIAN/conffiles"; echo x > "$P/lib/usr/share/test-lib/x"
printf '[Desktop Entry]\nType=Application\nName=Sample App\nExec=test-app\nMimeType=text/x-test;\n' > "$P/app/usr/share/applications/org.test.Sample.desktop"
cat > "$P/app/usr/bin/test-app" <<'G'
#!/bin/bash
cd ~; mkdir -p .config/Sample-App/a .cache/odd .strange .local/share/brief Documents
echo 1 > .config/Sample-App/a/b; echo 1 > .local/share/brief/x; echo letter > Documents/letter.txt; ln -s ~/Documents .strange/link
exec 8> .cache/odd/lock 9> .strange/lock; sleep 60
G
chmod 755 "$P/app/usr/bin/test-app"; mkdir -p "$T/m/opt/test"; for p in app lib; do dpkg-deb --root-owner-group -b "$P/$p" "$T/m/opt/test/$p.deb" > /dev/null; done
C=$T/m/home/yurt/.config; sed -i '/USB system notes/,$d' "$C/labwc/autostart"
cat > "$T/m/usr/local/bin/remove-test" <<'G'
#!/bin/bash
O=/yurt/remove.txt; exec > $O 2>&1; cd ~
files(){ sudo find /etc /usr /var /home /opt -xdev \( -path /var/log -o -path /var/cache -o -path '/var/lib/dpkg/*-old' -o -path /var/lib/systemd -o -path /home/yurt/.cache/fontconfig -o -path /home/yurt/.cache/mesa_shader_cache \) -prune -o -print | sort; }
sleep 20; yurt-shell settings storage & F=$!; sleep 5; kill $F; mkdir -p .config/autostart
printf '[Default Applications]\ntext/plain=yurt-text.desktop;org.test.Sample.desktop;\n' > .config/mimeapps.list
yurt-shell remove labwc && echo BAD system; systemctl start --no-ask-password 'yurt-module@drop-labwc.service' && echo BAD system2; which labwc
files > /tmp/before
sudo dpkg -i /opt/test/lib.deb /opt/test/app.deb >/dev/null; sudo apt-mark auto test-lib >/dev/null; cp /usr/share/applications/org.test.Sample.desktop .config/autostart/
sleep 1; yurt-shell start org.test.Sample; sleep 12; echo "notes:"; cat .local/state/yurt/traces
yurt-shell remove org.test.Sample && echo BAD while open
# its main program ends, a helper stays behind
pkill -f test-app; sleep 2; pgrep -x sleep; yurt-shell remove org.test.Sample stop; echo "code $?"
files > /tmp/after; echo "difference:"; diff /tmp/before /tmp/after; cat .config/mimeapps.list; dpkg -l test-app test-lib | grep -c ^.i
sync; echo off; sync; sudo poweroff
G
chmod 755 "$T/m/usr/local/bin/remove-test"; echo 'remove-test &' >> "$C/labwc/autostart"
umount "$T/m"; losetup -d "$L"; L=
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 4096 -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -device virtio-vga,xres=1366,yres=768 -display none -nic none & Q=$!
got(){ mcopy -n -i "$T/usb.img@@$((66*1048576))" ::remove.txt - 2>/dev/null; }
for ((i=0;i<130;i++)); do got | grep -q ^off && break; kill -0 $Q 2>/dev/null || break; sleep 3; done; got > "$T/remove.txt"; cat "$T/remove.txt"
ok(){ if grep -qE "$2" "$T/remove.txt"; then echo "ok: $1"; else echo "FAIL: $1"; H=1; fi; }
ok "it ran to its end" '^off'; ok "a part of the system is refused" '^/usr/bin/labwc'; ok "it is removed" '^code 0'
if grep -q BAD "$T/remove.txt"; then echo "FAIL: something was removed that must stay"; H=1; fi
# only what the user saved, the folder nobody can be sure of, the note about it, and the system's own empty folders for its lists are new
D=$(grep '^[<>]' "$T/remove.txt" | sort); W=$( (printf '> /home/yurt/%s\n' .local/share .local/share/brief .local/share/brief/x .local/state/yurt .local/state/yurt/traces Documents/letter.txt Documents; printf '> %s\n' /var/lib/yurt /var/lib/yurt/modules /var/lib/apt/lists/auxfiles) | sort)
E=$(comm -23 <(echo "$D") <(echo "$W")); if grep -q 'letter.txt' <<< "$D" && [ -z "$E" ]; then echo "ok: nothing else is different"; else echo "FAIL: also different: $E"; H=1; fi
exit $H
