#!/usr/bin/env python3
"""Regenerates monthly.json, the RFC 5545 reference expansions for the monthly BYDAY tests.

Each case's DTSTART matches its rule, where python-dateutil and RFC 5545 agree that DTSTART is
the first occurrence. Run with python-dateutil 2.9: python3 generate.py > monthly.json
"""
import json
from datetime import datetime

from dateutil import __version__
from dateutil.rrule import rrulestr

CASES = [
    ("20260113", "FREQ=MONTHLY;BYDAY=2TU;COUNT=24"),
    ("20260130", "FREQ=MONTHLY;BYDAY=-1FR;UNTIL=20271231"),
    ("20260130", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=24"),
    ("20260101", "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1,-1;COUNT=30"),
    ("20260329", "FREQ=MONTHLY;BYDAY=5SU;COUNT=12"),
    ("20260105", "FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3MO;COUNT=20"),
    ("20260104", "FREQ=MONTHLY;BYDAY=SA,SU;BYSETPOS=2;COUNT=15"),
    ("20260203", "FREQ=MONTHLY;BYDAY=TU;COUNT=20"),
    ("20260102", "FREQ=MONTHLY;BYDAY=-1MO,1FR;COUNT=20"),
    ("20240229", "FREQ=MONTHLY;BYDAY=-1TH;COUNT=30"),
    ("20260310", "FREQ=MONTHLY;INTERVAL=3;BYDAY=2TU;BYSETPOS=1;UNTIL=20300101"),
]

out = {"generator": f"python-dateutil {__version__}", "cases": []}
for dtstart, rule in CASES:
    start = datetime.strptime(dtstart, "%Y%m%d")
    dates = [d.date().isoformat() for d in rrulestr(rule, dtstart=start)]
    assert dates[0] == start.date().isoformat(), (rule, "DTSTART must match the rule")
    out["cases"].append({"dtstart": dtstart, "rrule": rule, "dates": dates})
print(json.dumps(out, indent=1))
