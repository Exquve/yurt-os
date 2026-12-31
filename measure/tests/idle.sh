#!/bin/bash
# Does memory grow while nobody uses the computer, or after windows were opened and closed? The cleanup (yurt-tidy) is off here,
# so that it cannot hide a cause. Boots a copy of the image in QEMU. Usage (root): idle.sh image.img rest|used [work directory] [minutes]
set -u
I=${1:?Usage: idle.sh image.img rest|used}; W=${2:-rest}; T=${3:-$(mktemp -d)}; N=${4:-8}; mkdir -p "$T/m"; H=0; Q=
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img")
trap '[ -z "$Q" ] || kill $Q 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
mount "$L" "$T/m" || exit 1
C=$T/m/home/yurt/.config; sed -i '/USB system notes/,$d' "$C/labwc/autostart"
rm -f "$T/m/usr/lib/systemd/system/timers.target.wants/yurt-tidy.timer"
cat > "$T/m/usr/local/bin/idle-test" <<G
#!/bin/bash
N=$N W=$W
G
cat >> "$T/m/usr/local/bin/idle-test" <<'G'
O=/yurt/idle.txt
snap(){ { awk -v n="$1" '{v[$1]=$2/1024}END{printf "%s used %d anon %d file %d shmem %d sreclaim %d sunreclaim %d pagetab %d stack %d percpu %d swap %d\n",n,v["MemTotal:"]-v["MemAvailable:"],v["AnonPages:"],v["Cached:"]+v["Buffers:"],v["Shmem:"],v["SReclaimable:"],v["SUnreclaim:"],v["PageTables:"],v["KernelStack:"],v["Percpu:"],v["SwapTotal:"]-v["SwapFree:"]}' /proc/meminfo
  sudo sh -c 'for p in /proc/[0-9]*; do r=$(awk "/^Pss_Anon/{print \$2}" $p/smaps_rollup 2>/dev/null); [ "${r:-0}" -lt 400 ] || echo "  $r $(tr "\0" " " < $p/cmdline | cut -c1-60)"; done' | sort -rn; } >> $O; sync; }
sleep 45; snap fresh
if [ $W = used ]; then
  for i in 1 2 3; do for a in files settings tasks store; do yurt-shell $a & F=$!; sleep 5; kill $F; wait $F; done; yurt-shell open menu; sleep 2; yurt-shell open menu; yurt-shell open control; sleep 2; yurt-shell open control; sleep 1; snap round-$i; done
  # a program that is not ours, and the helpers such programs start
  helpers(){ pgrep -f 'xdg-desktop-portal|xdg-document-portal|pipewire-pulse|at-spi' | wc -l; }
  yurt-shell start foot; sleep 6; busctl --user call org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.DBus.Peer Ping; systemctl --user start pipewire-pulse at-spi-dbus-bus
  sleep 10; echo "helpers-open $(helpers)" >> $O; snap open; pkill -x foot; sleep 20; echo "helpers-closed $(helpers)" >> $O
fi
for i in $(seq $N); do sleep 60; snap min-$i; done; echo off >> $O; sudo poweroff
G
chmod 755 "$T/m/usr/local/bin/idle-test"; echo 'idle-test >/tmp/idle.log 2>&1 &' >> "$C/labwc/autostart"
umount "$T/m"; losetup -d "$L"; L=
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 4096 -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -device virtio-vga,xres=1366,yres=768 -display none -nic none -device intel-hda -audiodev none,id=snd -device hda-duplex,audiodev=snd & Q=$!
got(){ mcopy -n -i "$T/usb.img@@$((66*1048576))" ::idle.txt - 2>/dev/null; }
for ((i=0;i<400;i++)); do got | grep -q ^off && break; kill -0 $Q 2>/dev/null || break; sleep 3; done; got > "$T/idle.txt"; grep -v '^  ' "$T/idle.txt"
a=$(awk '$1=="fresh"{print $3}' "$T/idle.txt"); b=$(awk '/^min-/{v=$3}END{print v}' "$T/idle.txt")
if [ -n "$a" ] && [ -n "$b" ] && [ "$b" -le $((a+10)) ]; then echo "ok ($W): no growth, $a to $b MB"; else echo "FAIL ($W): from ${a:-?} to ${b:-?} MB"; H=1; fi
if [ $W = used ]; then
  h=$(awk '/^helpers/{printf "%s ",$2}' "$T/idle.txt")
  if [ "${h%% *}" -gt 2 ] && [ "${h#* }" = "0 " ]; then echo "ok: helpers end with the last program that needs them"; else echo "FAIL: helpers $h"; H=1; fi
fi
exit $H
