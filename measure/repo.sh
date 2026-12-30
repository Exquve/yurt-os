#!/bin/bash
# Makes a folder with our packages into a package source: repo.sh FOLDER. Everything lies in one folder, as the files of a GitHub release do.
set -euo pipefail; cd "$1"
dpkg-scanpackages -m . 2>/dev/null | sed 's|^Filename: \./|Filename: |' > Packages; gzip -9kf Packages
{ printf 'Origin: Yurt OS\nLabel: Yurt OS\nSuite: stable\nArchitectures: amd64\nDate: %s\nSHA256:\n' "$(LC_ALL=C date -Ru)"; for f in Packages Packages.gz; do printf ' %s %s %s\n' "$(sha256sum < $f | cut -d' ' -f1)" "$(stat -c %s $f)" "$f"; done; } > Release
