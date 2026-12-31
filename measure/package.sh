#!/bin/bash
# Builds our own Debian packages: yurt-desktop (every Yurt OS) and yurt-live (only on the USB drive: installer and measuring).
# Usage: package.sh SHELL-PROGRAM OUTPUT-FOLDER. The version is 0.1.NUMBER-OF-COMMITS, or VERSION.
set -euo pipefail
B=$(cd "$(dirname "$0")" && pwd); S=$(realpath "$1"); OUT=$(realpath -m "$2"); mkdir -p "$OUT"; T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
V=${VERSION:-0.1.$(git -C "$B" rev-list --count HEAD)}
LIVE="usr/lib/yurt/yurt-install usr/local/bin/yurt-grow usr/local/bin/yurt-measure usr/local/bin/yurt-menu usr/share/yurt/sound.wav etc/systemd/system/yurt-grow.service"
ETC="etc/xdg/mimeapps.list etc/xdg/xdg-desktop-portal-wlr/config etc/xdg/xdg-desktop-portal/portals.conf etc/mpv/scripts/yurt.lua etc/pam.d/yurt-lock etc/fonts/conf.d/45-yurt.conf etc/systemd/journald.conf.d/yurt.conf etc/systemd/resolved.conf.d/yurt.conf etc/systemd/network/yurt.network etc/tmpfiles.d/yurt-zswap.conf etc/initramfs-tools/conf.d/yurt etc/initramfs/post-update.d/yurt"
D=$T/desktop L=$T/live; mkdir -p "$D/DEBIAN" "$L/DEBIAN"
cp -r "$B/overlay/usr" "$D/"; for f in $ETC; do install -D -m $([ -x "$B/overlay/$f" ] && echo 755 || echo 644) "$B/overlay/$f" "$D/$f"; done
for f in $LIVE; do mkdir -p "$L/$(dirname "$f")"; cp -p "$B/overlay/$f" "$L/$f"; rm -f "$D/$f"; done
install -Dm755 "$S" "$D/usr/bin/yurt-shell"; install -Dm644 -t "$D/usr/share/yurt/lang" "$B"/../shell/lang/*.conf; install -Dm644 -t "$D/usr/share/applications" "$B"/../shell/apps/*.desktop
install -Dm644 -t "$L/usr/share/applications" "$D"/usr/share/applications/yurt-{install,measure}.desktop; rm "$D"/usr/share/applications/yurt-{install,measure}.desktop
# what a person gets on an installed system: the same settings, without the measurement, and locked at the start
cp -r "$B/overlay/home/yurt" "$D/usr/share/yurt/home"
{ echo 'touch "$XDG_RUNTIME_DIR/desktop-started"'; echo '/usr/lib/yurt/yurt-start-lock &'; sed -n '2,4p' "$B/overlay/home/yurt/.config/labwc/autostart"; } > "$D/usr/share/yurt/home/.config/labwc/autostart"
echo "$V" > "$D/usr/share/yurt/version"
printf 'Package: yurt-desktop\nVersion: %s\nArchitecture: amd64\nMaintainer: Yurt OS <noreply@github.com>\nHomepage: https://github.com/Exquve/yurt-os\nDepends: libc6 (>= 2.39), labwc, swaybg, foot, iwd, pipewire, wireplumber, polkitd, grub2-common, btrfs-progs, mpv, mpv-mpris, poppler-utils, libarchive-tools, xdg-desktop-portal-wlr, cryptsetup-initramfs\nDescription: The desktop of Yurt OS and its system tools\n' "$V" > "$D/DEBIAN/control"
printf 'Package: yurt-live\nVersion: %s\nArchitecture: amd64\nMaintainer: Yurt OS <noreply@github.com>\nHomepage: https://github.com/Exquve/yurt-os\nDepends: yurt-desktop, btrfs-progs, dosfstools, efibootmgr, fdisk, ntfs-3g\nDescription: Installer and measuring tools of the Yurt OS USB drive\n' "$V" > "$L/DEBIAN/control"
# the licences: ours, the font's and those of the Rust libraries inside the program
for p in desktop live; do install -Dm644 "$B/../NOTICE" "$T/$p/usr/share/doc/yurt-$p/copyright"; printf '\nOn Debian systems the GPL is in /usr/share/common-licenses/GPL-3.\n' >> "$T/$p/usr/share/doc/yurt-$p/copyright"; done
{ printf '\n==== Figtree ====\n'; cat "$B/../shell/fonts/OFL.txt"; "$B/licences.py" "$B/../shell/Cargo.toml"; } >> "$D/usr/share/doc/yurt-desktop/copyright"
printf '/%s\n' $ETC > "$D/DEBIAN/conffiles"
cat > "$D/DEBIAN/postinst" <<'P'
#!/bin/sh
# on an installed system the start-up files follow the package
if [ "$1" = configure ] && [ -e /boot/efi/grub/grub.cfg ]; then /usr/lib/yurt/yurt-boot "" "$(findmnt -no UUID /)" || echo "yurt-desktop: the start menu was left as it is"; fi
[ ! -d /run/systemd/system ] || systemctl daemon-reload || true
P
chmod 755 "$D/DEBIAN/postinst"; chmod -R u+w,go-w "$D" "$L"
for p in desktop live; do dpkg-deb --root-owner-group -Zxz -b "$T/$p" "$OUT/yurt-${p}_${V}_amd64.deb" > /dev/null; done
echo "$OUT/yurt-desktop_${V}_amd64.deb"
