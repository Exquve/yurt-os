#!/bin/bash
# In QEMU: installs beside a pretend Windows (an NTFS partition with files and a start program that only says hello) on an
# old BIOS disk and on a UEFI disk, compares Windows' files, then starts both systems. Usage (root): beside.sh image.img [work directory]
# LOCK=1 locks the disk of Yurt OS with the password.
set -u
I=${1:?Usage: beside.sh image.img}; W=${2:-$(mktemp -d)}; B=$(cd "$(dirname "$0")/.." && pwd); mkdir -p "$W"
mon(){ python3 -c 'import socket,sys,time;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.3);s.sendall((sys.argv[2]+"\n").encode());time.sleep(.5)' "$1" "$2" 2>/dev/null; }
asks(){ python3 -c '
import sys
d=open(sys.argv[1],"rb").read().split(b"\n",3);w,h=map(int,d[1].split());p=d[3]
lit=[y for y in range(h) if max(p[y*w*3:(y+1)*w*3])>90]
sys.exit(not(lit and 60<lit[0] and lit[-1]-lit[0]<60 and lit[-1]<h/3))' "$1" 2>/dev/null; }
one(){
  local k=$1 T=$W/$1 H=0 L= P= F=() M U id w; mkdir -p "$T/m"; rm -f "$T"/*.{txt,log,ppm,mon}
  check(){ if [ "$2" = "$3" ]; then echo "ok: $k: $1"; else echo "FAIL: $k: $1 (expected $3, got $2)"; H=1; fi; }
  is(){ tr -d '\000\r' < "$1" 2>/dev/null | sed -nE "s/^(.*[^a-z])?$2 //p" | head -1; }
  part(){ losetup -f --show -o $(($2 * 1048576)) --sizelimit $(($3 * 1048576)) "$1"; }
  sums(){ (cd "$T/m" && find . -type f -print0 | sort -z | xargs -0 sha256sum); }
  M=$T/m; cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
  L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img"); mount "$L" "$M" || return 1
  tar -C "$B/overlay" --owner=0 --group=0 --mode=u+w,go-w -c usr/lib/yurt | tar -C "$M" --no-overwrite-dir -x
  C=$M/home/yurt/.config/labwc/autostart; sed -i '/USB system notes/,$d' "$C"; echo 'beside-test >/tmp/test.log 2>&1 &' >> "$C"
  echo '(first-test 2>&1 | logger -t first-test) &' >> "$M/usr/share/yurt/home/.config/labwc/autostart"
  echo "${LOCK:+yes}" > "$M/srv/lock"
  cat > "$M/usr/local/bin/beside-test" <<'G'
#!/bin/bash
O=/yurt/install.txt; say(){ echo "$@" >> $O; sync; }; I="sudo /usr/lib/yurt/yurt-install"
sleep 3; $I disks > /tmp/disks; line=$(awk -F'\t' '$1=="/dev/vda"' /tmp/disks); say "beside $(cut -f6 <<< "$line")"
answers(){ printf 'disk = /dev/vda\nidentity = %s\nbeside = %s\nroom = %s\nuser = ada\nname = Test\npassword = abc\nhost = test-pc\nlanguage = tr\nzone = Europe/Istanbul\nkeyboard = us,tr\nencrypt = %s\nask = Password\n' "$(cut -f2 <<< "$line")" "$1" "$2" "$(cat /srv/lock)"; }
p=$(cut -f6 <<< "$line" | cut -d' ' -f1)
r=; for t in "/dev/vda9 25" "$p 999" "$p 5" "$p x"; do answers ${t% *} ${t#* } | $I 2>/dev/null; r="$r$? $(cut -d' ' -f2 /run/yurt/install),"; done; say "refused $r"
answers "$p" 25 | $I; say "installed $? $(cat /run/yurt/install)"; sudo cp /run/yurt/install.log /yurt/; say "$(sudo sfdisk -d /dev/vda | grep ^/dev)"; sudo poweroff
G
  cat > "$M/usr/local/bin/first-test" <<'G'
#!/bin/bash
root(){ sudo -S -p '' "$@" <<< abc 2>/dev/null; }
root sh -c 'echo "$1" > /dev/ttyS0' - "start $(findmnt -no FSROOT /) $(findmnt -no FSROOT /home) $(grep -c ^/dev /proc/swaps) $(systemctl --failed --no-legend | wc -l)"; root poweroff
G
  chmod 755 "$M"/usr/local/bin/{beside,first}-test; umount "$M"; losetup -d "$L"
  # the pretend Windows, 60 GB, nearly at the end of its room there is a file, so data has to be moved
  rm -f "$T/disk.img"; truncate -s 60G "$T/disk.img"
  if [ "$k" = uefi ]; then
    printf 'label: gpt\nstart=2048,size=100MiB,type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\nsize=16MiB,type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE\nsize=59000MiB,type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7\nsize=500MiB,type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC\n' | sfdisk -q "$T/disk.img"
    L=$(part "$T/disk.img" 1 100); mkfs.vfat -F32 "$L" > /dev/null; losetup -d "$L"; E=$T/disk.img@@1M; mmd -i "$E" ::EFI ::EFI/Microsoft ::EFI/Microsoft/Boot
    printf 'serial --unit=0 --speed=115200\nterminal_output serial\necho "windows started"\nsleep 2\nhalt\n' > "$T/win.cfg"
    grub-mkstandalone -O x86_64-efi --modules="serial echo sleep halt" -o "$T/win.efi" "boot/grub/grub.cfg=$T/win.cfg" 2> /dev/null; mcopy -i "$E" "$T/win.efi" ::EFI/Microsoft/Boot/bootmgfw.efi
    w="117 59000"; F=(-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file="$T/v.fd"); cp /usr/share/OVMF/OVMF_VARS_4M.fd "$T/v.fd"
  else
    printf 'label: dos\nstart=2048,size=100MiB,type=7,bootable\nsize=61000MiB,type=7\n' | sfdisk -q "$T/disk.img"; w="101 61000"
    # Windows' start partition: says hello on the serial line
    L=$(part "$T/disk.img" 1 100); mkntfs -Q -q -F -p 2048 -H 255 -S 63 "$L" 2> /dev/null
    python3 - "$L" <<'G'
import sys
m=b"\r\nwindows started\r\n\0"; c=bytes.fromhex("31c08ed8be")+(0x7c54+24).to_bytes(2,"little")+bytes.fromhex("ac08c07409b40131d2cd1490ebf2f4ebfd")
b=open(sys.argv[1],"r+b"); b.seek(0); s=bytearray(b.read(512)); s[0:3]=b"\xeb\x52\x90"; s[0x54:0x54+24+len(m)]=c.ljust(24,b"\x90")+m; s[510:512]=b"\x55\xaa"; b.seek(0); b.write(s)
G
    losetup -d "$L"
  fi
  sleep 1.1 # mkntfs makes the number of a file system from the clock; two in one second would be the same
  L=$(part "$T/disk.img" $w); mkntfs -Q -q -F -L Windows "$L" 2> /dev/null; ntfs-3g "$L" "$M"; mkdir -p "$M/Users/Test" "$M/Windows"
  for n in $(seq 12); do head -c 60000000 /dev/urandom > "$M/Users/Test/photo $n.jpg"; done; echo "önemli" > "$M/Users/Test/ödev.txt"; seq 300 | while read -r n; do echo "$n" > "$M/Windows/$n.dll"; done
  sums > "$T/before"; umount "$M"; sync; losetup -d "$L"; dd if="$T/disk.img" of="$T/mbr" bs=440 count=1 status=none
  local Q=(qemu-system-x86_64 "${F[@]}" -accel tcg,thread=multi -cpu max -smp 2 -m 2500 -device virtio-vga -display none -device qemu-xhci -nic none -drive file="$T/disk.img",if=virtio,format=raw,cache=unsafe)
  "${Q[@]}" -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 & P=$!
  for ((i=0;i<${TRIES:-600};i++)); do kill -0 $P 2>/dev/null || break; sleep 2; done; kill $P 2>/dev/null
  mcopy -n -i "$T/usb.img@@$((66*1048576))" ::install.txt ::install.log "$T/" 2>/dev/null; cat "$T/install.txt"
  check "Windows can give room" "$(is "$T/install.txt" beside | grep -cE '^/dev/vda[0-9] [3-5][0-9]$')" 1
  check "wrong answers are refused" "$(is "$T/install.txt" refused)" "1 changed,1 room,1 room,1 room,"; check "it installs" "$(is "$T/install.txt" installed)" "0 done"
  L=$(part "$T/disk.img" ${w% *} $(($(sfdisk -d "$T/disk.img" | grep -m1 "start= *$((${w% *}*2048))," | sed -E 's/.*size= *([0-9]+).*/\1/') / 2048)))
  check "Windows' file system is whole" "$(ntfsresize -i -f "$L" > "$T/ntfs.log" 2>&1; echo $?)" 0; ntfs-3g -o ro "$L" "$M" && sums > "$T/after"; umount "$M"; losetup -d "$L"
  check "every file of Windows is the same" "$(cmp "$T/before" "$T/after" 2>&1 | head -1)" ""
  if [ "$k" = uefi ]; then check "Windows' start files are the same" "$(mtype -i "$T/disk.img@@1M" ::EFI/Microsoft/Boot/bootmgfw.efi | cmp - "$T/win.efi" 2>&1)" ""; fi
  check "the partition table is in order" "$(sfdisk -V "$T/disk.img" > "$T/table.log" 2>&1; echo $?)" 0
  # first start: Yurt OS by itself after a few seconds; second: Windows from the menu
  "${Q[@]}" -serial file:"$T/yurt.txt" -monitor unix:"$T/a.mon",server,nowait & P=$!
  local again=0 # the start menu's own words look like the question: the password is typed again while it stands there
  for ((i=0;i<120;i++)); do
    kill -0 $P 2>/dev/null || break; [ $i != 5 ] || mon "$T/a.mon" "screendump $T/menu.ppm"; sleep 1.5
    if [ -n "${LOCK:-}" ] && [ $i -ge $again ]; then mon "$T/a.mon" "screendump $T/ask.ppm"; if asks "$T/ask.ppm"; then sleep 2; for c in a b c ret; do mon "$T/a.mon" "sendkey $c"; done; again=$((i + 14)); fi; fi
  done; kill $P 2>/dev/null
  check "Yurt OS starts by itself" "$(is "$T/yurt.txt" start)" "/@ /@home $([ -n "${LOCK:-}" ] && echo 0 || echo 1) 0"
  "${Q[@]}" -serial file:"$T/win.txt" -monitor unix:"$T/b.mon",server,nowait & P=$!
  # any key stops the clock of the menu, and the last entry stays the last one however often "down" is pressed
  for ((i=0;i<20;i++)); do mon "$T/b.mon" "sendkey down"; done; mon "$T/b.mon" "screendump $T/last.ppm"
  for ((i=0;i<30;i++)); do [ $((i % 6)) != 0 ] || mon "$T/b.mon" "sendkey ret"; grep -aqs "windows started" "$T/win.txt" && break; sleep 1; done; kill $P 2>/dev/null
  check "Windows starts from the menu" "$(grep -aqs "windows started" "$T/win.txt" && echo yes)" yes
  return $H
}
one bios > "$W/bios.log" 2>&1 & a=$!; one uefi > "$W/uefi.log" 2>&1 & b=$!; wait $a; x=$?; wait $b; y=$?; cat "$W/bios.log" "$W/uefi.log"; exit $((x + y))
