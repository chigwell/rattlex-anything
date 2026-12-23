"""JSONL stateful reference with an optional deliberate cursor regression."""
import argparse
import json
import sys

parser = argparse.ArgumentParser()
parser.add_argument("--wrong", action="store_true")
options = parser.parse_args()

position = 0
for line in sys.stdin:
    step = json.loads(line)
    if step["op"] == "new":
        position = step["args"][0]
    elif step["op"] == "advance":
        position += step["args"][0] + int(options.wrong)
    else:
        raise ValueError(f"unknown operation {step['op']}")
    print(json.dumps({"position": position}))
