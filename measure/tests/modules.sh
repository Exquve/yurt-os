#!/bin/bash
# Adds and removes every module in a throwaway copy of the built system (needs internet).
# Usage (root): modules.sh BUILD/root [module or app]; ON_DISK=folder keeps the copy there, nvidia needs 6 GB.
set -u; ROOT=${1:?Usage: modules.sh BUILD/root}; W=$(mktemp -d -p "${ON_DISK:-/tmp}"); M=$W/m; H=0; B=$(cd "$(dirname "$0")/.." && pwd)
check(){ if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAIL: $1 (expected $3, got $2)"; H=1; fi; }
trap 'umount "$M"/{proc,dev} "$M" 2>/dev/null; if mountpoint -q "$W"; then umount "$W"; rmdir "$W"; else rm -rf --one-file-system "$W"; fi' EXIT
[ -n "${ON_DISK:-}" ] || mount -t tmpfs tmpfs "$W"; mkdir "$W"/{u,w,m}; mount -t overlay overlay -o "lowerdir=$ROOT,upperdir=$W/u,workdir=$W/w" "$M" || exit 1
mount -t proc proc "$M/proc"; mount --bind /dev "$M/dev"
tar -C "$B/overlay" --owner=0 --group=0 --mode=u+w,go-w -c usr | tar -C "$M" --no-overwrite-dir -x
rm -f "$M/etc/resolv.conf"; cp /etc/resolv.conf "$M/etc/"
for f in "${CURL_CA_BUNDLE:-}" "${SSL_CERT_FILE:-}"; do [ ! -f "$f" ] || install -Dm644 "$f" "$M$f"; done # behind a proxy with its own certificate
printf '#!/bin/sh\nexit 101\n' > "$M/usr/sbin/policy-rc.d"; chmod 755 "$M/usr/sbin/policy-rc.d"
run(){ chroot "$M" /usr/lib/yurt/yurt-module "$1"; echo $?; }
list(){ chroot "$M" dpkg-query -W -f '${db:Status-Status} ${Package}\n' | sort; }
# names of all files; lists, reports and dpkg's own copies change all the time
files(){ (cd "$M" && find etc usr var opt home root -xdev \( -path var/lib/apt -o -path var/cache -o -path var/log -o -path var/lib/yurt -o -path var/lib/dpkg -o -name __pycache__ \) -prune -o -print | sort); }
state(){ cat "$M/run/yurt/module"; }
names=$(cd "$B/overlay/usr/share/yurt/modules" && ls ./*.conf | sed 's|./||;s|\.conf$||'); first=$(list); all=$(files)
if [ -n "${2:-}" ]; then names=$2; else names=$(grep -v nvidia <<< "$names"); fi
check "an unknown name is refused" "$(run 'add-nothing' | tail -1)" 2
check "a path is refused" "$(run 'add-../../etc/x' | tail -1)" 2
for n in $names; do
  c=$(ls "$M"/usr/share/yurt/{modules,apps}/"$n.conf" 2>/dev/null)
  size=$(du -sm "$M/usr" | cut -f1); check "$n is added" "$(run "add-$n" | tail -1) $(state)" "0 $n done"
  for p in $(sed -n 's/^packages *= *//p' "$c"); do check "$n: $p is there" "$(chroot "$M" dpkg-query -W -f '${db:Status-Status}' "$p")" installed; done
  echo "   $n: $(($(du -sm "$M/usr" | cut -f1) - size)) MB, new: $(comm -13 <(echo "$first") <(list) | cut -d' ' -f2 | tr '\n' ' ')"
  check "$n is removed" "$(run "remove-$n" | tail -1) $(state)" "0 $n done"
  up=$(sed -n 's/^inside *= *//p' "$c"); [ -z "$up" ] || run "remove-$up" > /dev/null # the one around it came along and stays
  check "$n leaves no package" "$(diff <(echo "$first") <(list))" ""; check "$n leaves no file" "$(diff <(echo "$all") <(files) | grep '^[<>]' | head -20)" ""
done
[ -z "${2:-}" ] || exit $H
# a package that another program needs by now must stay with it
run add-screenshots > /dev/null; mkdir -p "$W/d/DEBIAN"; printf 'Package: needs-grim\nVersion: 1\nArchitecture: all\nMaintainer: test <test@example.invalid>\nDepends: grim\nDescription: test\n' > "$W/d/DEBIAN/control"
dpkg-deb -b "$W/d" "$M/tmp/x.deb" > /dev/null; chroot "$M" dpkg -i /tmp/x.deb > /dev/null
check "removing works while another program needs a part" "$(run remove-screenshots | tail -1)" 0
check "that part stays" "$(list | grep -cE '^installed (grim|needs-grim)$')" 2; check "the rest is gone" "$(list | grep -c '^installed slurp$')" 0
# without internet
rm -f "$M"/var/lib/apt/lists/*Packages*; echo 'nameserver 127.0.0.9' > "$M/etc/resolv.conf"; echo 'Acquire::http::Proxy "http://127.0.0.1:9";' > "$M/etc/apt/apt.conf.d/99none"
check "no internet is reported" "$(run add-game | tail -1) $(state)" "1 game failed internet"; check "and nothing is marked as added" "$(ls "$M/var/lib/yurt/modules")" ""
exit $H
