#!/bin/bash
# Builds the USB image of the Yurt OS measurement version. Usage (root): ./build.sh output.img [work directory]
# DEV=1 adds the remote access tool from dev/ for test PCs.
set -euo pipefail
OUT=$(realpath -m "${1:?Usage: build.sh output.img}"); WORK=${2:-$(dirname "$OUT")/build}; B=$(cd "$(dirname "$0")" && pwd)
ROOT=$WORK/root; MNT=$WORK/mnt; MIRROR=http://deb.debian.org/debian; LOOPS=()
mapfile -t PKGS < <(grep -v '^#' "$B/packages.txt" | tr ' ' '\n' | sed '/^$/d')
cleanup(){ set +e; for m in "$ROOT/proc" "$MNT"/{proc,sys,dev} "$MNT"; do mountpoint -q "$m" && umount "$m"; done; for d in "${LOOPS[@]}"; do [ -n "$d" ] && losetup -d "$d"; done; }
trap cleanup EXIT
mkdir -p "$WORK" "$MNT"

# no manuals and no translations of other programs, but every licence
DPKG=$'path-exclude=/usr/share/doc/*\npath-include=/usr/share/doc/*/copyright\npath-exclude=/usr/share/man/*\npath-exclude=/usr/share/locale/*'
# start again when the package list or these rules have changed
READY=$(cat "$B/packages.txt"; echo "$DPKG")
if [ "$READY" != "$(cat "$ROOT/.ready" 2>/dev/null)" ]; then
  rm -rf --one-file-system "$ROOT"
  debootstrap --variant=minbase --components=main,non-free-firmware trixie "$ROOT" $MIRROR
  cat > "$ROOT/etc/apt/sources.list" <<L
deb $MIRROR trixie main non-free-firmware
deb $MIRROR trixie-updates main non-free-firmware
deb http://security.debian.org/debian-security trixie-security main non-free-firmware
L
  echo "$DPKG" > "$ROOT/etc/dpkg/dpkg.cfg.d/yurt"
  mkdir -p "$ROOT/etc/initramfs-tools/conf.d"; echo RESUME=none > "$ROOT/etc/initramfs-tools/conf.d/yurt"
  mount -t proc proc "$ROOT/proc"
  export DEBIAN_FRONTEND=noninteractive LC_ALL=C.UTF-8
  chroot "$ROOT" apt-get update -qq
  chroot "$ROOT" apt-get install -y -qq --no-install-recommends "${PKGS[@]}" > "$WORK/apt.log" 2>&1 || { tail -20 "$WORK/apt.log"; exit 1; }
  # Console font with Turkish letters: take this one file without installing the package
  chroot "$ROOT" sh -ec 'cd /tmp; apt-get download -qq console-setup-linux; mkdir -p /usr/share/yurt; dpkg-deb --fsys-tarfile console-setup-linux_*.deb | tar -xO ./usr/share/consolefonts/Lat15-Fixed16.psf.gz > /usr/share/yurt/console.psf.gz; rm console-setup-linux_*.deb'
  chroot "$ROOT" apt-get clean; rm -rf "$ROOT"/var/lib/apt/lists/*; umount "$ROOT/proc"
  echo "$READY" > "$ROOT/.ready"
fi

# our files and settings; nothing that an earlier test run left here
rm -rf "$ROOT"/tmp/* "$ROOT"/home/yurt/{.cache,.config,.sudo_as_admin_successful}
grep -q '^yurt:' "$ROOT/etc/passwd" || { chroot "$ROOT" useradd -m -u 1000 -s /bin/bash -G video,input,render,audio,sudo yurt; chroot "$ROOT" passwd -q -d yurt; }
tar -C "$B/overlay" --owner=0 --group=0 --mode=u+w,go-w -c . | tar -C "$ROOT" --no-overwrite-dir -x
# our shell, with its language packs
(cd "$B/../shell" && cargo build --release --locked --target-dir "$WORK/shell")
"$B/package.sh" "$WORK/shell/release/yurt-shell" "$WORK/packages" > /dev/null; V=$(ls -t "$WORK"/packages/yurt-desktop_*.deb | head -1 | sed 's/.*_\(.*\)_amd64.deb/\1/')
rm -rf "$ROOT/usr/share/yurt/home"; mkdir -p "$ROOT/run/packages"; cp "$WORK"/packages/yurt-*"_${V}_"*.deb "$ROOT/run/packages/"
chroot "$ROOT" sh -c 'dpkg -i --force-confnew /run/packages/*.deb' > "$WORK/packages.log" 2>&1 || { cat "$WORK/packages.log"; exit 1; }; rm -r "$ROOT/run/packages"
# what the system consists of: everything else was added by its user
chroot "$ROOT" dpkg-query -W -f '${Package}\n' | sort -u > "$ROOT/usr/share/yurt/base-packages"
[ -z "${DEV:-}" ] || cp "$B"/dev/usr/local/bin/* "$ROOT/usr/local/bin/"  # see dev/
chroot "$ROOT" chown -R yurt:yurt /home/yurt; chmod 440 "$ROOT/etc/sudoers.d/yurt"
echo yurt > "$ROOT/etc/hostname"; printf '127.0.0.1 localhost yurt\n' > "$ROOT/etc/hosts"; echo LANG=C.UTF-8 > "$ROOT/etc/default/locale"
ln -sf /usr/share/zoneinfo/Etc/UTC "$ROOT/etc/localtime"; ln -sf ../run/systemd/resolve/stub-resolv.conf "$ROOT/etc/resolv.conf"
: > "$ROOT/etc/machine-id"; mkdir -p "$ROOT/yurt"
chroot "$ROOT" systemctl -q enable yurt-grow systemd-networkd systemd-resolved systemd-timesyncd iwd
chroot "$ROOT" systemctl -q disable apt-daily.timer apt-daily-upgrade.timer systemd-networkd-wait-online.service 2>/dev/null || true
# USB drives: starts when Files asks for it
chroot "$ROOT" systemctl -q disable udisks2.service
# not needed at idle: the audio filter example; PulseAudio support starts through its socket when an app asks
chroot "$ROOT" systemctl -q --global disable filter-chain.service pipewire-pulse.service
chroot "$ROOT" systemctl -q --global enable pipewire-pulse.socket

# image: BIOS boot, EFI, report, swap, root
SIZE=$(($(du -sm "$ROOT" | cut -f1) + 1500)); rm -f "$OUT"; truncate -s $((SIZE + 720))M "$OUT"
sgdisk -n1:0:+1M -t1:ef02 -n2:0:+64M -t2:ef00 -n3:0:+128M -t3:0700 -c3:YURT-REPORT -n4:0:+512M -t4:8200 -n5:0:0 -t5:8300 "$OUT" >/dev/null
# one loop device per partition: does not depend on the kernel scanning partitions
part(){ sgdisk -i "$1" "$OUT" | awk -v a="$2" -F': ' '$1==a{split($2,x," ");print x[1]}'; }
for n in 2 3 4 5; do
  LOOPS[n]=$(losetup -f --show -o $(($(part $n 'First sector') * 512)) --sizelimit $(($(part $n 'Partition size') * 512)) "$OUT")
done
mkfs.vfat -n YURTEFI "${LOOPS[2]}" >/dev/null; mkfs.vfat -n YURT-REPORT "${LOOPS[3]}" >/dev/null; mkswap -q "${LOOPS[4]}"
mkfs.ext4 -q -m 1 -L YURTROOT "${LOOPS[5]}"
uuid(){ blkid -s UUID -o value "${LOOPS[$1]}"; }
mount "${LOOPS[5]}" "$MNT"; cp -a "$ROOT/." "$MNT/"; rm -f "$MNT/.ready"; mkdir -p "$MNT/boot/grub"
cat > "$MNT/etc/fstab" <<L
UUID=$(uuid 5) / ext4 noatime,errors=remount-ro 0 1
UUID=$(uuid 4) none swap nofail 0 0
UUID=$(uuid 3) /yurt vfat nofail,uid=1000,gid=1000,umask=022 0 0
L
cat > "$MNT/boot/grub/grub.cfg" <<L
set timeout=3
insmod all_video
set gfxpayload=1024x768x32,auto
set default=0
search --no-floppy --fs-uuid --set=root $(uuid 5)
A="root=UUID=$(uuid 5) rw quiet loglevel=3 transparent_hugepage=never systemd.gpt_auto=0"
menuentry "Yurt OS measurement" { linux /vmlinuz \$A ; initrd /initrd.img }
menuentry "Yurt OS measurement (if the screen stays black)" { linux /vmlinuz \$A nomodeset ; initrd /initrd.img }
L
sed -i 's/^A=/set A=/' "$MNT/boot/grub/grub.cfg"
# legacy BIOS: boot code in the first sector, GRUB core in the BIOS boot partition
G=$MNT/usr/lib/grub/i386-pc; mkdir -p "$MNT/boot/grub/i386-pc"; cp "$G"/*.mod "$G"/*.lst "$MNT/boot/grub/i386-pc/"
printf 'search --no-floppy --fs-uuid --set=root %s\nset prefix=($root)/boot/grub\n' "$(uuid 5)" > "$MNT/tmp/early.cfg"
chroot "$MNT" grub-mkimage -O i386-pc -o /tmp/core.img -c /tmp/early.cfg -p /boot/grub biosdisk part_gpt ext2 search search_fs_uuid normal linux configfile
python3 -I - "$OUT" "$G/boot.img" "$MNT/tmp/core.img" "$(part 1 'First sector')" "$(part 1 'Partition size')" <<'PY'
import struct, sys
image, boot, core, start, count = *sys.argv[1:4], int(sys.argv[4]), int(sys.argv[5])
b = bytearray(open(boot, 'rb').read()); c = bytearray(open(core, 'rb').read())
assert len(b) == 512 and len(c) <= count * 512, 'GRUB core does not fit its partition'
struct.pack_into('<Q', b, 0x5c, start)      # first sector of the core
b[0x66:0x68] = b'\x90\x90'                # fix the drive number passed by some BIOSes
struct.pack_into('<Q', c, 0x1f4, start + 1) # rest of the core
with open(image, 'r+b') as f:
    f.seek(0); old = f.read(512)
    b[0x1b8:0x200] = old[0x1b8:0x200]    # keep the partition table
    b[0x1be] = 0x80                       # some old BIOSes look for this flag
    f.seek(0); f.write(b); f.seek(start * 512); f.write(c)
PY
rm -f "$MNT/tmp/early.cfg" "$MNT/tmp/core.img"
# UEFI: Debian's signed boot files, copied without mounting the partition
ESP=$WORK/efi; rm -rf "$ESP"; mkdir -p "$ESP/EFI/BOOT" "$ESP/EFI/debian"
cp "$MNT/usr/lib/shim/shimx64.efi.signed" "$ESP/EFI/BOOT/BOOTX64.EFI"; cp "$MNT/usr/lib/shim/mmx64.efi.signed" "$ESP/EFI/BOOT/mmx64.efi"
cp "$MNT/usr/lib/grub/x86_64-efi-signed/grubx64.efi.signed" "$ESP/EFI/BOOT/grubx64.efi"
printf 'search --no-floppy --fs-uuid --set=root %s\nset prefix=($root)/boot/grub\nconfigfile $prefix/grub.cfg\n' "$(uuid 5)" > "$ESP/EFI/debian/grub.cfg"
mcopy -s -i "${LOOPS[2]}" "$ESP/EFI" ::
echo "Root: $(du -sm "$ROOT" | cut -f1) MB, image: $((SIZE + 720)) MB"
