#!/usr/bin/env python3
"""Amendment A7's device wrapper (docs/research/amendment-A7-llm-dream.md §A7.2): record where the
local Ollama holds its models (/api/ps: size_vram = size is the GPU, 0 the CPU) and nvidia-smi, and
the load average, before and after a command (a research-dev or v0.7-dev harness run, or a dream),
then run nothing else. Python 3, stdlib only.

    python3 eval/research2/a7_device.py --ollama-url http://localhost:11434 --out dev-a7.device.json \\
        --label research-dev-a7-llmq -- python3 eval/research/run_research_eval.py ...

The command's own stdout and stderr pass through; the exit status is the command's. A run whose two
snapshots name different devices for the same model is marked "device_changed": true (A7: such a run
is invalid and is repeated).
"""
import argparse
import json
import os
import subprocess
import sys
import time
from collections import OrderedDict

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from run_eval2 import llm_device_snapshot  # noqa: E402


def snapshot(url):
    s = llm_device_snapshot(url)
    try:
        s["load_avg"] = list(os.getloadavg())
    except OSError:
        s["load_avg"] = None
    return s


def devices(snap):
    return {m.get("name"): m.get("device") for m in snap.get("ollama_ps") or []}


def changed(before, after):
    b, a = devices(before), devices(after)
    return any(name in a and a[name] != dev for name, dev in b.items())


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ollama-url", default="http://localhost:11434")
    ap.add_argument("--out", required=True, help="JSON record of the two snapshots")
    ap.add_argument("--label", default="")
    ap.add_argument("cmd", nargs=argparse.REMAINDER, help="-- the command to run")
    args = ap.parse_args()
    cmd = args.cmd[1:] if args.cmd[:1] == ["--"] else args.cmd
    if not cmd:
        ap.error("no command (put it after --)")
    rec = OrderedDict([("label", args.label), ("cmd", cmd), ("before", snapshot(args.ollama_url))])
    t = time.time()
    rc = subprocess.run(cmd).returncode
    rec["seconds"] = round(time.time() - t, 3)
    rec["rc"] = rc
    rec["after"] = snapshot(args.ollama_url)
    rec["device_changed"] = changed(rec["before"], rec["after"])
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(rec, f, indent=2)
        f.write("\n")
    if rec["device_changed"]:
        print(f"a7_device: the device changed during the run ({devices(rec['before'])} -> {devices(rec['after'])}): "
              "the run is invalid (A7 §A7.2)", file=sys.stderr)
    sys.exit(rc)


if __name__ == "__main__":
    main()
