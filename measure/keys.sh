#!/bin/bash
# Makes the keyboard tables for the password of a locked disk (overlay/usr/share/yurt/keys). Needs kbd and console-setup.
set -eu; cd "$(dirname "$0")/overlay/usr/share/yurt/keys"
for k in tr tr:f de es fr it; do ckbcomp -layout "${k%%:*}" -variant "$(cut -s -d: -f2 <<< "$k")" | loadkeys -bu - > "${k/:/}"; done
