#!/usr/bin/env python3
"""The jobs of launchd as Androi leaves them (rust/src/ios.rs, prune_launchd): prune_launchd.py ROOT"""
import os
import plistlib
import sys

p = sys.argv[1] + '/System/Library/xpc/launchd.plist'
if not os.path.exists(p + '.orig'):
    os.rename(p, p + '.orig')
names = lambda f: {l.strip() for l in open(f) if l.strip() and l[0] != '#'}
off, kept = names('rust/src/disabled-daemons.txt'), names('rust/src/kept-daemons.txt')
d = plistlib.load(open(p + '.orig', 'rb'))
jobs = {k: j for k, j in d['LaunchDaemons'].items() if j.get('Label') in kept or j.get('Label') not in off}
for j in jobs.values():
    if j.get('Label') not in kept:
        for k in ('RunAtLoad', 'KeepAlive', 'LaunchEvents'):
            j.pop(k, None)
print(len(jobs), 'jobs of', len(d['LaunchDaemons']))
d['LaunchDaemons'] = jobs
plistlib.dump(d, open(p, 'wb'), fmt=plistlib.FMT_BINARY)
