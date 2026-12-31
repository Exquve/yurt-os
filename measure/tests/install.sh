#!/bin/bash
# In QEMU: installs from the USB image to an empty disk next to a disk with someone's files, then starts the installed
# system on a BIOS and on a UEFI PC, unlocks it, and lets a broken update go back.
# Usage (root): install.sh image.img [work directory]; START=1 keeps the installed disk of the last run; LOCK=1 locks the disk with the password.
set -u
I=${1:?Usage: install.sh image.img}; T=${2:-$(mktemp -d)}; mkdir -p "$T/m"; H=0; B=$(cd "$(dirname "$0")/.." && pwd); L=
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
is(){ sed -n "s/^$2 //p" "$1" 2>/dev/null | tr -d '\r' | head -1; }
trap 'jobs -p | xargs -r kill 2>/dev/null; mountpoint -q "$T/m" && umount "$T/m"; [ -z "$L" ] || losetup -d "$L"' EXIT
Q=(qemu-system-x86_64 -accel tcg,thread=multi -cpu max -device virtio-vga,xres=1280,yres=720 -display none -device qemu-xhci)
mon(){ python3 -c 'import socket,sys,time;s=socket.socket(socket.AF_UNIX);s.connect(sys.argv[1]);time.sleep(.3);s.sendall((sys.argv[2]+"\n").encode());time.sleep(1)' "$1" "$2" 2>/dev/null; }

if [ -z "${START:-}" ]; then
  cp --sparse=always "$I" "$T/usb.img"; truncate -s +1G "$T/usb.img"
  L=$(losetup -f --show -o $(($(sgdisk -i5 "$T/usb.img" | awk '/First sector/{print $3}')*512)) "$T/usb.img"); mount "$L" "$T/m" || exit 1; M=$T/m
  tar -C "$B/overlay" --owner=0 --group=0 --mode=u+w,go-w -c usr | tar -C "$M" --no-overwrite-dir -x
  for v in 1 2; do p=$T/pkg$v; mkdir -p "$p/DEBIAN" "$p/usr/share/yurt-test"; echo $v > "$p/usr/share/yurt-test/version"
    printf 'Package: yurt-test\nVersion: %s\nArchitecture: all\nMaintainer: test <test@localhost>\nDescription: test\n' $v > "$p/DEBIAN/control"; done
  # version 2 breaks the start, as a bad kernel would
  bad='rm -f /initrd.img'; [ -z "${LOCK:-}" ] || bad=': > "$(readlink -f /initrd.img)"'
  printf '#!/bin/sh\n%s\n' "$bad" > "$T/pkg2/DEBIAN/postinst"; chmod 755 "$T/pkg2/DEBIAN/postinst"
  mkdir -p "$M/srv/repo"; dpkg-deb -b "$T/pkg1" "$M/srv/repo/1.deb" > /dev/null; dpkg-deb -b "$T/pkg2" "$M/srv/repo/2.deb" > /dev/null; chroot "$M" dpkg -i /srv/repo/1.deb > /dev/null
  (cd "$M/srv/repo" && dpkg-scanpackages . 2>/dev/null > Packages); rm -f "$M/etc/apt/sources.list" "$M/etc/apt/sources.list.d/yurt.sources"; echo 'deb [trusted=yes] file:/srv/repo ./' > "$M/etc/apt/sources.list.d/test.list"
  C=$M/home/yurt/.config/labwc/autostart; sed -i '/USB system notes/,$d' "$C"; echo 'install-test >/tmp/test.log 2>&1 &' >> "$C"
  echo '(first-test 2>&1 | logger -t first-test) &' >> "$M/usr/share/yurt/home/.config/labwc/autostart"
  echo "${LOCK:+encrypt = yes}" > "$M/srv/lock"
  cat > "$M/usr/local/bin/install-test" <<'G'
#!/bin/bash
O=/yurt/install.txt; say(){ echo "$@" >> $O; sync; }; I="sudo /usr/lib/yurt/yurt-install"
sleep 3; $I disks > /tmp/disks; say "disks $(cut -f1,5 /tmp/disks | tr '\t\n' ': ')"
id=$(awk -F'\t' '$1=="/dev/vda"{print $2}' /tmp/disks); usb=$(lsblk -no PKNAME "$(findmnt -no SOURCE /)")
answers(){ printf 'disk = %s\nidentity = %s\nerase = %s\nuser = %s\nname = Test Person\npassword = a b=c\nhost = test-pc\nlanguage = tr\nzone = %s\nkeyboard = us,tr\n' "$1" "$2" "$3" "$4" "$5"; [ ! -s /srv/lock ] || cat /srv/lock; echo "ask = Disk ışığı"; }
Z=Europe/Istanbul; r=; before=$(sudo head -c 50000000 /dev/vda | md5sum)
try(){ answers "$@" | $I 2>/dev/null; r="$r$? $(cut -d' ' -f2 /run/yurt/install),"; }
try "/dev/$usb" "$(lsblk -dbno SIZE,MODEL,SERIAL "/dev/$usb" | tr -s ' ' _)" yes ada $Z; try /dev/vda "$id" no ada $Z; try /dev/vda other yes ada $Z
try /dev/vda "$id" yes 'root' $Z; try /dev/vda "$id" yes 'Bad;x' $Z; try /dev/vda "$id" yes ada ../../etc/passwd; say "refused $r"
[ "$(sudo head -c 50000000 /dev/vda | md5sum)" = "$before" ]; say "untouched $?"
s=$SECONDS; answers /dev/vda "$id" yes ada $Z | $I; say "installed $? $(cat /run/yurt/install) in $((SECONDS-s)) s"; sudo cp /run/yurt/install.log /yurt/; say "left $(findmnt -rn | grep -c /run/yurt/target)"
say off; sudo poweroff
G
  cat > "$M/usr/local/bin/first-test" <<'G'
#!/bin/bash
# on the installed system, as its user
root(){ sudo -S -p '' "$@" <<< 'a b=c' 2>/dev/null; }; say(){ root sh -c 'echo "$1" > /dev/ttyS0' - "$*"; }
say "start $(findmnt -no FSROOT /) $(uname -r)"; sleep 12
say "locked $(pgrep -fc 'yurt-shell lock-screen')"; for _ in $(seq 60); do pgrep -f 'yurt-shell lock-screen' > /dev/null || break; sleep 2; done; say "unlocked $(pgrep -fc 'yurt-shell lock-screen')"
sudo -k; sudo -n true 2>/dev/null; say "sudo $?"; say "who $(id -un) $(id -u) $(getent passwd yurt | wc -l) $(hostname) $(readlink /etc/localtime | cut -d/ -f5-) $(cat ~/.config/yurt/shell.conf | tr -d ' ')"
say "fstab $(grep -c ^/dev /proc/swaps) $(findmnt -no FSROOT /home) $(findmnt -no OPTIONS / | grep -o 'compress=zstd:1')"; say "failed $(systemctl --failed --no-legend | wc -l)"
say "memory $(free -m | awk 'NR==2{print $3}')"; say "leftovers $(ls /usr/local/bin/yurt-menu /etc/sudoers.d/yurt /usr/lib/yurt/yurt-install 2>/dev/null | wc -l)"
say "disk $(lsblk -no TYPE "$(findmnt -no SOURCE / | sed 's/\[.*//')" | head -1) $(awk 'NR==2{print $1}' /proc/swaps)"
if ! [ -e ~/second ] && ! [ -e /etc/yurt/disk ]; then
  # another keyboard works at once: the same keys no longer open the lock
  E=~/.config/labwc/environment; sed -i 's/^XKB_DEFAULT_LAYOUT=.*/XKB_DEFAULT_LAYOUT=tr,us/' $E; pkill -HUP -x labwc; sleep 2; yurt-shell lock & sleep 8; say turkish
  for _ in $(seq 60); do pgrep -f 'yurt-shell lock-screen' > /dev/null || break; sleep 2; done; say "keyboard $(pgrep -fc 'yurt-shell lock-screen')"; pkill -f 'yurt-shell lock'
  sed -i 's/^XKB_DEFAULT_LAYOUT=.*/XKB_DEFAULT_LAYOUT=us,tr/' $E; pkill -HUP -x labwc
fi
version(){ cat /usr/share/yurt-test/version; }
if ! [ -e ~/second ]; then
  touch ~/second; systemctl start --no-ask-password yurt-update@auto-off.service; say "automatic $? $(ls /var/lib/yurt/update/off)"
  systemctl start --no-ask-password yurt-update@check.service; say "found $? $(cat /var/lib/yurt/update/waiting)"
  systemctl start --no-ask-password yurt-update@run.service; say "updated $? $(version) $(cat /var/lib/yurt/update/failed)"
  say "$(root tail -3 /run/yurt/update.log | tr '\n' ' ')"; say broken; root systemctl reboot
else
  for _ in $(seq 60); do [ -e /var/lib/yurt/update/back ] && break; sleep 2; done
  say "end $(findmnt -no FSROOT /) $(version) $(ls /var/lib/yurt/update/back) trial=$(root grub-editenv /boot/efi/grub/grubenv list | tr '\n' ' ')"
  systemctl start --no-ask-password yurt-update@run.service; say "again $? $(version)"; root poweroff
fi
G
  chmod 755 "$M"/usr/local/bin/{install,first}-test; umount "$M"; losetup -d "$L"; L=
  # the empty disk holds an old Windows partition; the other one is somebody's and is never named
  for d in disk other; do rm -f "$T/$d.img"; truncate -s 20G "$T/$d.img"; sgdisk -n1:0:+2G -t1:0700 "$T/$d.img" > /dev/null; printf '\xeb\x52\x90NTFS    ' | dd of="$T/$d.img" bs=1M seek=1 conv=notrunc status=none; done
  sum=$(sha256sum < "$T/other.img")
  "${Q[@]}" -smp 4 -m 2500 -drive if=none,id=u,file="$T/usb.img",format=raw,cache=unsafe -device usb-storage,drive=u,bootindex=1 -nic none \
    -drive file="$T/disk.img",if=virtio,format=raw,cache=unsafe -drive file="$T/other.img",if=virtio,format=raw,cache=unsafe & P=$!
  for ((i=0;i<${TRIES:-450};i++)); do kill -0 $P 2>/dev/null || break; sleep 2; done; kill $P 2>/dev/null
  rm -f "$T"/install.{txt,log}; mcopy -n -i "$T/usb.img@@$((66*1048576))" ::install.txt ::install.log "$T/" 2>/dev/null; R=$T/install.txt; cat "$R"
  check "only the two inner disks are offered" "$(is "$R" disks | grep -o '/dev/[a-z]*' | tr '\n' ' ')" "/dev/vda /dev/vdb "
  check "wrong answers are refused" "$(is "$R" refused)" "1 disk,1 confirm,1 changed,1 user,1 user,1 zone,"; check "and write nothing" "$(is "$R" untouched)" 0
  check "it installs" "$(is "$R" installed | cut -d' ' -f1,2)" "0 done"; check "nothing stays mounted" "$(is "$R" left)" 0
  check "the other disk is untouched" "$([ "$(sha256sum < "$T/other.img")" = "$sum" ] && echo yes)" yes
  [ $H = 0 ] || exit 1
fi

asks(){ python3 -c '
import sys
d=open(sys.argv[1],"rb").read().split(b"\n",3);w,h=map(int,d[1].split());p=d[3]
lit=[y for y in range(h) if max(p[y*w*3:(y+1)*w*3])>90]
sys.exit(not(lit and 60<lit[0] and lit[-1]-lit[0]<60 and lit[-1]<h/3))' "$1" 2>/dev/null; }
start(){ # both kinds of PC at the same time, each with its own copy
  local k=$1 F=() i; cp --sparse=always "$T/disk.img" "$T/$k.img"; rm -f "$T/$k.txt" "$T/$k.mon"
  [ "$k" = uefi ] && { cp /usr/share/OVMF/OVMF_VARS_4M.ms.fd "$T/v.fd"; F=(-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.ms.fd -drive if=pflash,format=raw,file="$T/v.fd" -machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on); }
  "${Q[@]}" "${F[@]}" -smp 2 -m 2500 -drive file="$T/$k.img",if=virtio,format=raw,cache=unsafe -nic none -serial file:"$T/$k.txt" -monitor unix:"$T/$k.mon",server,nowait & local P=$!
  for ((n=1;n<=2;n++)); do
    if [ -n "${LOCK:-}" ]; then # the question stands alone on a black screen
      for ((i=0;i<150;i++)); do mon "$T/$k.mon" "screendump $T/$k-ask$n.ppm"; asks "$T/$k-ask$n.ppm" && break; sleep 2; done; sleep 2; mon "$T/$k.mon" "screendump $T/$k-ask$n.ppm"
      for c in x ret; do mon "$T/$k.mon" "sendkey $c"; done; sleep 12; for c in a spc b equal c ret; do mon "$T/$k.mon" "sendkey $c"; done
      for ((i=0;i<150;i++)); do [ "$(grep -cs ^locked "$T/$k.txt" || true)" -ge $n ] 2>/dev/null && break; sleep 2; done; mon "$T/$k.mon" "screendump $T/$k-$n.ppm"; continue
    fi
    for ((i=0;i<150;i++)); do [ "$(grep -cs ^locked "$T/$k.txt" || true)" -ge $n ] 2>/dev/null && break; kill -0 $P 2>/dev/null || break; sleep 2; done
    mon "$T/$k.mon" "screendump $T/$k-$n.ppm"; for c in x ret; do mon "$T/$k.mon" "sendkey $c"; done; sleep 6; mon "$T/$k.mon" "screendump $T/$k-$n-wrong.ppm"
    for c in ctrl-a a spc b equal c ret; do mon "$T/$k.mon" "sendkey $c"; done
    [ $n = 1 ] || continue
    for ((i=0;i<60;i++)); do grep -qs ^turkish "$T/$k.txt" && break; sleep 2; done; for c in a spc b shift-0 c ret; do mon "$T/$k.mon" "sendkey $c"; done
  done
  for ((i=0;i<60;i++)); do kill -0 $P 2>/dev/null || break; sleep 2; done; kill $P 2>/dev/null
}
start bios & a=$!; start uefi & b=$!; wait $a $b
for k in bios uefi; do R=$T/$k.txt; cat "$R"
  check "$k: starts from the disk" "$(is "$R" start | cut -d' ' -f1)" /@; check "$k: locked at the start" "$(is "$R" locked)" $([ -n "${LOCK:-}" ] && echo 0 || echo 1); check "$k: the password unlocks" "$(is "$R" unlocked)" 0
  [ -n "${LOCK:-}" ] && check "$k: the disk is locked" "$(is "$R" disk)" "crypt /swap/file" || check "$k: another keyboard works at once" "$(is "$R" keyboard)" 0
  check "$k: sudo asks for a password" "$(is "$R" sudo)" 1; check "$k: user, name, time zone, language" "$(is "$R" who)" "ada 1000 0 test-pc Europe/Istanbul language=tr"
  check "$k: swap, own place for files, compression" "$(is "$R" fstab)" "$([ -n "${LOCK:-}" ] && echo 0 || echo 1) /@home compress=zstd:1"; check "$k: no failed service" "$(is "$R" failed)" 0; check "$k: nothing left of the USB tools" "$(is "$R" leftovers)" 0
  check "$k: the user may switch updates" "$(is "$R" automatic)" "0 /var/lib/yurt/update/off"; check "$k: an update is found" "$(is "$R" found)" "0 yurt-test 2"; check "$k: and installed" "$(is "$R" updated)" "0 2 "
  check "$k: a system that does not start goes back" "$(is "$R" end)" "/@ 1 /var/lib/yurt/update/back trial="; check "$k: the same update is not tried again" "$(is "$R" again)" "0 1"
done
exit $H
