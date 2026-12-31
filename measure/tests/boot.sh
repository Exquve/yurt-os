#!/bin/bash
# Boots the image in QEMU. ENTRY=1 tries the "screen stays black" entry. Usage (root): boot.sh image.img bios|uefi [work directory]
# Needs qemu-system-x86, ovmf, gdisk, mtools.
set -u
[ -s "${1:-}" ] || { echo "No image: ${1:-}"; exit 1; }
I=$1; MODE=$2; T=${3:-$(mktemp -d)}; mkdir -p "$T"; H=0
check(){ if [ "$2" = "$3" ]; then echo "ok ($MODE): $1"; else echo "FAIL ($MODE): $1 (expected $3, got $2)"; H=1; fi; }
cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"  # a drive larger than the image
# internal disk that looks like it holds Windows and a swap partition
rm -f "$T/disk.img"; truncate -s 300M "$T/disk.img"; sgdisk -n1:0:+200M -t1:0700 -n2:0:0 -t2:8200 "$T/disk.img" >/dev/null
mkfs.ext4 -q -F -E offset=1048576 -L Windows "$T/disk.img" 200M; mkswap -q -o $((201*1048576)) "$T/disk.img" 2>/dev/null
before=$(sha256sum < "$T/disk.img")
if [ -n "${ENTRY:-}" ]; then # another entry of the boot menu
  L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img"); mkdir -p "$T/m"; mount "$L" "$T/m"
  sed -i "s/set default=0/set default=$ENTRY/" "$T/m/boot/grub/grub.cfg"; umount "$T/m"; losetup -d "$L"
fi
F=(); [ "$MODE" = uefi ] && { cp /usr/share/OVMF/OVMF_VARS_4M.ms.fd "$T/v.fd"; F=(-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.ms.fd -drive if=pflash,format=raw,file="$T/v.fd" -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on); }
rm -f "$T/mon" "$T/qmp" "$T/stick.img"; truncate -s 64M "$T/stick.img"; sgdisk -n1:0:0 -t1:0700 "$T/stick.img" >/dev/null; mkfs.vfat -n STICK --offset 2048 "$T/stick.img" 60000 >/dev/null
qemu-system-x86_64 -accel tcg,thread=multi -cpu max -smp 2 -m 4096 "${F[@]}" -device qemu-xhci -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 \
  -drive if=none,id=stick,file="$T/stick.img",format=raw,cache=unsafe -device usb-storage,drive=stick,removable=on -device usb-tablet -qmp unix:"$T/qmp",server,nowait \
  -drive file="$T/disk.img",if=virtio,format=raw -device virtio-vga,xres=${WIDTH:-1920},yres=${HEIGHT:-1080} -display none -nic user -device intel-hda -audiodev none,id=snd -device hda-duplex,audiodev=snd -monitor unix:"$T/mon",server,nowait & Q=$!
mon(){ python3 -c 'import socket,sys,time;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.3);s.sendall((sys.argv[2]+"\n").encode());time.sleep(1.5)' "$T/mon" "$1"; }
click(){ python3 - "$T/qmp" "$1" "$2" "${3:-left}" <<'P'
import json,socket,sys,time
s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);f=s.makefile("rw")
def do(c,**a): f.write(json.dumps({"execute":c,"arguments":a})+"\n");f.flush();time.sleep(.3)
do("qmp_capabilities")
do("input-send-event",events=[{"type":"abs","data":{"axis":k,"value":int(int(v)*32767/m)}} for k,v,m in (("x",sys.argv[2],1920),("y",sys.argv[3],1080))])
for d in (True,False): do("input-send-event",events=[{"type":"btn","data":{"down":d,"button":sys.argv[4]}}])
P
}
report(){ mcopy -n -i "$T/usb.img@@$((66*1048576))" ::report-1.txt "$T/report.txt" 2>/dev/null; }
for ((i=0;i<${TRIES:-85};i++)); do sleep 3; kill -0 $Q 2>/dev/null || break; report && break; done
sleep 25; mon "screendump $T/screen.ppm"
# lock with Super+L, unlock with Enter (this image has no password)
mon "sendkey meta_l-l"; sleep 4; locked=no; from=$SECONDS
for ((i=0;i<30;i++)); do mon "screendump $T/lock.ppm"
  # the landscape has no black part, unlike a screen that is locked but not drawn yet
  python3 -c 'import sys;d=open(sys.argv[1],"rb").read();m=d[len(d)//3:len(d)//3+30000];sys.exit(max(m)<40 or min(m)==0)' "$T/lock.ppm" && { locked=yes; break; }; done
echo "lock screen drawn after $((SECONDS-from)) s"; mon "sendkey ret"; sleep 8
# Files: open the USB drive, make a folder on it, eject
mon "sendkey meta_l-e"; sleep 8; click 460 500; sleep 10; mon "screendump $T/files.ppm"; click 1328 172; sleep 3
for t in o k ret; do mon "sendkey $t"; done; sleep 3; used=$(od -An -tu1 -j $((1048576+37)) -N1 "$T/stick.img" | tr -d " "); mon "screendump $T/files2.ppm"; click 564 500; ejected=no
# FAT marks a drive that is in use; the mark goes away when it is ejected
for ((i=0;i<20;i++)); do [ "$(od -An -tu1 -j $((1048576+37)) -N1 "$T/stick.img" | tr -d ' ')" = 0 ] && { ejected=yes; break; }; sleep 2; done
echo "ejected after $((i*2)) s"; sleep 3; mon "screendump $T/files3.ppm"; mon "sendkey alt-f4"; sleep 2
# start Measurement from the menu of the desktop, which a right click opens
click 100 100 right; sleep 3; for t in m e a s u; do mon "sendkey $t"; done; mon "screendump $T/apps.ppm"; mon "sendkey ret"; sleep 8
# its menu: 1 (Wi-Fi, no card in this machine), Enter, then 0 (shut down)
for t in 1 ret; do mon "sendkey $t"; done; sleep 6; mon "screendump $T/screen2.ppm"; for t in ret 0 ret; do mon "sendkey $t"; done; off=no
 for ((i=0;i<20;i++)); do kill -0 $Q 2>/dev/null || { off=yes; break; }; sleep 2; done; kill $Q 2>/dev/null; wait $Q 2>/dev/null
check "report written" "$([ -s "$T/report.txt" ] && echo yes)" yes
check "internal disk untouched" "$(sha256sum < "$T/disk.img")" "$before"
check "swap only on the USB drive" "$(awk '/^SwapTotal/{print int($2/1024+1)}' "$T/report.txt" 2>/dev/null)" 512
P5=$(sgdisk -i5 "$T/usb.img"); fs=$(dumpe2fs -h "$T/usb.img?offset=$(($(awk '/First sector/{print $3}' <<<"$P5")*512))" 2>/dev/null | awk '/^Block count/{c=$3}/^Block size/{print c*$3/1048576}')
old=$(( $(sgdisk -i5 "$I" | awk '/^Partition size/{print $3}') / 2048 ))
check "file system grew to fill the drive" "$(awk -v a="$fs" -v b="$old" 'BEGIN{print (a>b+900)?"yes":"no: " a " MB, was " b}')" yes
check "lock screen drawn" "$locked" yes
check "files writes to a USB drive" "$(mdir -b -i "$T/stick.img@@1M" 2>/dev/null | tr -d "\n/:")" ok
check "the USB drive is ejected" "$used $ejected" "1 yes"
check "shut down from the menu" "$off" yes
exit $H
