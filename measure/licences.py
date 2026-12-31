#!/usr/bin/env -S python3 -I
"""Prints the licence texts of the libraries that are built into the program. Usage: licences.py Cargo.toml"""
import json, pathlib, subprocess, sys
run = lambda *a: subprocess.run(["cargo", *a, "--manifest-path", sys.argv[1], "--locked"], check=True, capture_output=True, text=True).stdout
used = {tuple(l.split()[:2]) for l in run("tree", "-e", "normal", "--prefix", "none", "--target", "x86_64-unknown-linux-gnu").splitlines() if l.strip()}
texts = {}
for p in json.loads(run("metadata", "--format-version", "1"))["packages"]:
    if (p["name"], "v" + p["version"]) not in used or p["source"] is None:
        continue
    files = [f for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE"))]
    text = "\n".join(f.read_text(errors="replace").strip() for f in files)
    texts.setdefault(text, []).append(f"{p['name']} {p['version']} ({p['license']}), {', '.join(p['authors'])}")
for text, names in texts.items():
    print("\n==== " + "\n     ".join(names) + " ====\n" + text)
