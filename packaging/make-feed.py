#!/usr/bin/env python3
"""Write the update feed (latest.json) that installed copies of MOHAN read.

    python3 packaging/make-feed.py VERSION DIR [NOTES_FILE] > DIR/latest.json

DIR holds the installers named MOHAN-<VERSION>-mac.zip and MOHAN-<VERSION>-windows-setup.exe (either may be
missing). Each is listed with its size and SHA-256; the app refuses a download that does not match.
"""
import hashlib, json, os, sys

version, folder = sys.argv[1], sys.argv[2]
notes = open(sys.argv[3], encoding="utf-8").read().strip() if len(sys.argv) > 3 else ""
feed = {"version": version, "notes": notes[:1200]}
for key, name in (("mac", f"MOHAN-{version}-mac.zip"), ("windows", f"MOHAN-{version}-windows-setup.exe")):
    path = os.path.join(folder, name)
    if os.path.isfile(path):
        h = hashlib.sha256()
        with open(path, "rb") as f:
            for block in iter(lambda: f.read(1 << 20), b""):
                h.update(block)
        feed[key] = {"file": name, "sha256": h.hexdigest(), "size": os.path.getsize(path)}
json.dump(feed, sys.stdout, indent=2)
print()
