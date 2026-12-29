#!/bin/bash
# Tests yurt-measure against a fake /proc; does not touch the system.
set -u
B=$(cd "$(dirname "$0")/.." && pwd); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; H=0
m="$B/overlay/usr/local/bin/yurt-measure"
mem(){ mkdir -p "$T/proc"; printf 'MemTotal: %d kB\nMemFree: 1 kB\nMemAvailable: %d kB\nShmem: 0 kB\n' 4096000 $((4096000-$1*1024)) > "$T/proc/meminfo"; }
run(){ YURT_ROOT=$T YURT_OUT=${1:-$T/out} "$m" idle; }
check(){ if grep -qF -- "$2" <<<"$1"; then echo "ok: $3"; else echo "FAIL: $3 (expected: $2)"; H=1; fi; }
mkdir "$T/out"
mem 200; c=$(run); check "$c" "RAM (idle): 200 MB" "idle RAM"; check "$c" "With shell: 225 MB" "shell share"; check "$c" "RESULT: UNDER THE LIMIT" "under the limit"
mem 225; c=$(run); check "$c" "RESULT: UNDER THE LIMIT" "exactly 250 is allowed"
mem 230; c=$(run); check "$c" "RESULT: OVER THE LIMIT" "over the limit"
check "$(ls "$T/out")" "report-3.txt" "three separate reports"; check "$(cat "$T/out/report-1.txt")" "RAM (idle): 200 MB" "first report kept"
c=$(run "$T/missing/dir"); check "$?" 0 "no crash when it cannot save"; check "$c" "RAM (idle): 230 MB" "still shown when it cannot save"; check "$c" "could not be saved" "says it could not save"
mkdir -p "$T/home/yurt" "$T/run/user/1000"; echo "GL renderer: llvmpipe (LLVM)" > "$T/home/yurt/labwc.log"; echo "graphics card" > "$T/run/user/1000/renderer"
check "$(run)" "Drawn by: CPU" "software drawing is reported"
echo "text console (the desktop did not start)" > "$T/run/user/1000/renderer"; check "$(run)" "RESULT: NOT MEASURED" "no verdict without a desktop"
mkdir -p "$T/proc/42"; echo tester > "$T/proc/42/comm"; printf 'Pss: 20480 kB\nPss_Anon: 5120 kB\nPss_File: 14336 kB\nPss_Shmem: 1024 kB\n' > "$T/proc/42/smaps_rollup"
check "$(run)" "    20 MB   own     6 MB  tester" "own memory is separate from file cache"
mkdir -p "$T/proc/43"; echo yurt-shell > "$T/proc/43/comm"; mem 240
c=$(run); if grep -q "With shell" <<<"$c"; then echo "FAIL: shell counted twice"; H=1; else echo "ok: a running shell is not counted twice"; fi
exit $H
