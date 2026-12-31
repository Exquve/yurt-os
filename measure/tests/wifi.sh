#!/bin/bash
# Connects to a real access point from the Wi-Fi panel, with two virtual Wi-Fi cards.
# Also checks that PulseAudio support is off at idle and starts when an app connects.
# Usage (root): wifi.sh image.img [work directory]
set -u
T=${2:-$(mktemp -d)}; mkdir -p "$T/m"; cp --sparse=always "$1" "$T/w.img"; O=$(($(sgdisk -i5 "$T/w.img" | awk '/First sector/{print $3}')*512))
attach(){ L=$(losetup -f --show -o $O "$T/w.img"); mount "$L" "$T/m"; }; detach(){ umount "$T/m"; losetup -d "$L"; }
attach
echo mac80211_hwsim > "$T/m/etc/modules-load.d/testap.conf"
printf '[Unit]\nAfter=iwd.service\n[Service]\nExecStart=/bin/sh -c "for i in 1 2 3 4 5 6 7 8 9; do sleep 4; iwctl device wlan1 set-property Mode ap; sleep 2; iwctl ap wlan1 start testnet yurt1234 && break; done; sleep infinity"\n[Install]\nWantedBy=multi-user.target\n' > "$T/m/etc/systemd/system/testap.service"
cat > "$T/m/usr/local/bin/testpulse" <<'X'
#!/usr/bin/perl
use IO::Socket::UNIX; $ENV{XDG_RUNTIME_DIR}="/run/user/1000"; my $u="systemctl --user is-active pipewire-pulse.service";
sleep 3 until -e "/yurt/report-1.txt"; chomp(my $a=`$u`);
my $s=IO::Socket::UNIX->new(Peer=>"/run/user/1000/pulse/native"); sleep 8; chomp(my $b=`$u`);
open F,">/yurt/pulse.txt"; print F "$a $b\n"; close F; system "sync";
X
chmod +x "$T/m/usr/local/bin/testpulse"; printf '[Service]\nUser=yurt\nExecStart=/usr/local/bin/testpulse\n[Install]\nWantedBy=multi-user.target\n' > "$T/m/etc/systemd/system/testpulse.service"
ln -s ../testpulse.service "$T/m/etc/systemd/system/multi-user.target.wants/testpulse.service"
ln -s ../testap.service "$T/m/etc/systemd/system/multi-user.target.wants/testap.service"; detach
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 4096 -drive file="$T/w.img",if=virtio,format=raw,cache=unsafe -device virtio-vga,xres=1280,yres=800 -device usb-ehci -device usb-tablet -qmp unix:"$T/qmp",server,nowait -display none -nic none -monitor unix:"$T/mon",server,nowait & Q=$!
mon(){ python3 -c 'import socket,sys,time;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.2);s.sendall((sys.argv[2]+"\n").encode());time.sleep(.4)' "$T/mon" "$1"; }
typ(){ local i; for ((i=0;i<${#1};i++)); do mon "sendkey ${1:i:1}"; done; mon "sendkey ret"; }
click(){ python3 - "$T/qmp" "$1" "$2" <<'P'
import json,socket,sys,time
s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); f=s.makefile("rw"); f.readline()
def do(c,**a): f.write(json.dumps({"execute":c,"arguments":a})+"\n"); f.flush(); f.readline()
do("qmp_capabilities")
do("input-send-event",events=[{"type":"abs","data":{"axis":x,"value":int(v)*32767//n}} for x,v,n in (("x",sys.argv[2],1280),("y",sys.argv[3],800))]); time.sleep(.5)
for d in (True,False): do("input-send-event",events=[{"type":"btn","data":{"down":d,"button":"left"}}]); time.sleep(.2)
P
}
ready(){ for ((i=0;i<70;i++)); do mdir -i "$T/w.img@@$((66*1048576))" "::report-$1.txt" >/dev/null 2>&1 && break; sleep 3; done; sleep 20; }
ready 1
click 860 758; sleep 8; mon "screendump $T/panel.ppm" # the Wi-Fi mark in the bar
click 848 617; sleep 12; mon "screendump $T/list.ppm"; click 780 647; sleep 5; mon "screendump $T/ask.ppm"
typ yurt1234; sleep 22; mon "screendump $T/screen.ppm"; mon system_powerdown
for ((i=0;i<20;i++)); do kill -0 $Q 2>/dev/null || break; sleep 2; done; kill $Q 2>/dev/null; wait $Q 2>/dev/null
attach; if [ -s "$T/m/var/lib/iwd/testnet.psk" ]; then echo "ok: connected to Wi-Fi"; H=0; else echo "FAIL: could not connect to Wi-Fi"; H=1; fi; detach
p=$(mtype -i "$T/w.img@@$((66*1048576))" ::pulse.txt 2>/dev/null); if [ "$p" = "inactive active" ]; then echo "ok: PulseAudio support starts on demand"; else echo "FAIL: PulseAudio support ($p)"; H=1; fi
exit $H
