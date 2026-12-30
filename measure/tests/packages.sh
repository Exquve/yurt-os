#!/bin/bash
# Our own programs come as packages: a newer yurt-desktop is found and installed, nothing else is accepted from our source,
# and Debian's updates arrive when our source does not answer. Usage (root, internet): packages.sh BUILD/root SHELL-PROGRAM
set -u; ROOT=${1:?}; P=${2:?}; W=$(mktemp -d); M=$W/m; H=0; B=$(cd "$(dirname "$0")/.." && pwd)
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
trap 'umount "$M"/{proc,dev} "$M" 2>/dev/null; if mountpoint -q "$W"; then umount "$W"; rmdir "$W"; else rm -rf --one-file-system "$W"; fi' EXIT
mount -t tmpfs tmpfs "$W"; mkdir "$W"/{u,w,m}; mount -t overlay overlay -o "lowerdir=$ROOT,upperdir=$W/u,workdir=$W/w" "$M" || exit 1
mount -t proc proc "$M/proc"; mount --bind /dev "$M/dev"; rm -f "$M/etc/resolv.conf"; cp /etc/resolv.conf "$M/etc/"
install -m755 "$B/overlay/usr/lib/yurt/yurt-lists" "$M/usr/lib/yurt/"
at="chroot $M"; version(){ $at dpkg-query -W -f '${Version}' yurt-desktop; }
A=$M/etc/apt/sources.list.d/yurt.sources; sed -i 's|^URIs: .*|URIs: https://127.0.0.1:9/|' "$A"
$at /usr/lib/yurt/yurt-lists > "$W/log" 2>&1; check "Debian's lists arrive without our source" "$? $(ls "$M"/var/lib/apt/lists/*trixie-security*Packages* | grep -c .)" "0 2"
mkdir -p "$M/srv/own"; VERSION=99 "$B/package.sh" "$P" "$M/srv/own" > /dev/null
mkdir -p "$W/bad/DEBIAN"; printf 'Package: labwc\nVersion: 99\nArchitecture: amd64\nMaintainer: x <x@localhost>\nDescription: must not be taken\n' > "$W/bad/DEBIAN/control"; dpkg-deb -b "$W/bad" "$M/srv/own/bad.deb" > /dev/null
"$B/repo.sh" "$M/srv/own"; sed -i 's|^URIs: .*|URIs: file:/srv/own/|' "$A"
$at /usr/lib/yurt/yurt-lists >> "$W/log" 2>&1; check "our source is read" $? 0
$at sh -c 'DEBIAN_FRONTEND=noninteractive apt-get upgrade -y -o Dpkg::Options::=--force-confold' >> "$W/log" 2>&1; check "the upgrade works" $? 0
check "our programs are new" "$(version) $(cat "$M/usr/share/yurt/version")" "99 99"; check "nothing else comes from our source" "$($at dpkg-query -W -f '${Version}' labwc | grep -c '^99$')" 0
[ $H = 0 ] || tail -20 "$W/log"
$at dpkg --purge yurt-live > /dev/null 2>&1; check "without the USB tools" "$(ls "$M/usr/lib/yurt/yurt-install" "$M/usr/local/bin/yurt-menu" "$M/usr/share/applications/yurt-install.desktop" 2>/dev/null | wc -l) $($at dpkg -V yurt-desktop | grep -vc /usr/share/doc)" "0 0"
exit $H
