#!/usr/bin/env python3
import json
import sys

def normalize(value):
    if isinstance(value, dict):
        return {key: normalize(item) for key, item in value.items()
                if key not in {"request_id", "started_at", "ended_at", "at"}}
    if isinstance(value, list):
        return [normalize(item) for item in value]
    return value

with open(sys.argv[1], encoding="utf-8") as first, open(sys.argv[2], encoding="utf-8") as second:
    left = normalize(json.load(first)["envelope"])
    right = normalize(json.load(second)["envelope"])
if left != right:
    print(json.dumps({"baseline": left, "resumed": right}, indent=2), file=sys.stderr)
    raise SystemExit("resumed envelope differs from uninterrupted envelope")
