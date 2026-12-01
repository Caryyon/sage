#!/usr/bin/env python3
"""Amendment A9's run wrapper (docs/research/amendment-A9-llm-dream-v2.md §A9.6, §A9.12).

One harness run of one arm on one split, with what A9 asks of every run:

- the date pin: the harness runs under eval/research2/a7_shift_clock.c (LD_PRELOAD) with
  SHIFT_SECONDS = 86,400 x (local days since 2026-12-01), so every note is titled with 2026-12-01.
  A run whose local date changes between its start and its end is marked "crossed_midnight" (its
  notes may carry another date: check them, and repeat the run if they do);
- A9's sandbox prefixes (sage-r5d-rd-, sage-r5d-v7-, sage-r5d-eval2-), HOME = SAGE_HOME, '.sage -> .';
- the device records: Ollama's /api/ps and nvidia-smi, the load average and the date, before and
  after the run (a run in which the arm's model is ever on the CPU or split is invalid, §A9.3);
- the arm's flags, built from the arm, the prompt-set file (absolute path) and the gate (research dev and v0.7
  dev; on DEV2, after the freeze, the frozen arm's variant in eval/research2/a9-variants.json, its frozen file and
  gate checked first):

  arm        dream flags                                                   search flags
  A0         -                                                             -
  DREAM2     --no-bridges --llm --infer --infer-prompts P                  --cube --cube-arm infer --cube-gate G --cube-prompts P
  NULL2      as DREAM2 plus --infer-no-store                               as DREAM2
  NULL2-ctl  none (the harness's --dream-null)                             as DREAM2
  LLMQ2      -                                                             --cube --cube-arm llmq --cube-gate G --cube-prompts P

  python3 eval/research2/a9_harness.py rd DREAM2 --name I1-rd-DREAM2 --prompts eval/research2/a9-prompts/a9-p1.json \\
      --gate a5 --config /tmp/sage-r5d-llm-qwen2.5-14b.toml --sage-bin /tmp/sage-r5d-eval/bin/sage-cli \\
      --out-dir /tmp/sage-r5d-eval/res [--keep-sandbox]

The results JSON is OUT-DIR/NAME.json and the record OUT-DIR/NAME.device.json. Research dev runs
with K = 5 and 10 and --dream (before, dream, after) for the dream arms; v0.7 dev with K = 5 and
--dream (learn, dream, search). Python 3, stdlib only. Never reads ~/sage-eval-sealed.
"""
import argparse
import datetime
import json
import os
import subprocess
import sys
import time
from collections import OrderedDict

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.dirname(HERE)
sys.path.insert(0, HERE)
from run_eval2 import llm_device_snapshot  # noqa: E402

PIN_DATE = datetime.date(2026, 12, 1)
SPLITS = {"rd": ("eval/research/dev", "sage-r5d-rd-"), "v7": ("eval/dev", "sage-r5d-v7-"),
          "dev2": ("eval/research2/dev", "sage-r5d-eval2-")}
ARMS = ("A0", "DREAM2", "NULL2", "NULL2-ctl", "LLMQ2")
SEALED = os.path.realpath(os.path.expanduser("~/sage-eval-sealed"))
SHIM_SRC = os.path.join(HERE, "a7_shift_clock.c")


def arm_flags(arm, prompts, gate):
    """(dream flags or None, search flags, harness flags) of an arm."""
    if arm == "A0":
        return None, [], []
    search_arm = "llmq" if arm == "LLMQ2" else "infer"
    search = ["--cube", "--cube-arm", search_arm, "--cube-gate", gate, "--cube-prompts", prompts]
    if arm == "LLMQ2":
        return None, search, []
    if arm == "NULL2-ctl":
        return None, search, ["--dream-null"]
    dream = ["--no-bridges", "--llm", "--infer", "--infer-prompts", prompts]
    if arm == "NULL2":
        dream.append("--infer-no-store")
    return dream, search, ["--dream"]


VARIANTS = os.path.join(HERE, "a9-variants.json")
FROZEN = {"DREAM2": "frozen-dream2.json", "NULL2": "frozen-dream2.json", "NULL2-ctl": "frozen-dream2.json",
          "LLMQ2": "frozen-llmq2.json"}


def check_frozen_dev2(a, prompts):
    """The DEV2 variant of a frozen arm, after checking the frozen file and gate; None for A0."""
    if not any(os.path.exists(os.path.join(HERE, "a9-prompts", f)) for f in set(FROZEN.values())):
        raise SystemExit("DEV2 is closed until the freeze (§A9.2)")
    if a.arm == "A0":
        return None
    path = os.path.join(HERE, "a9-prompts", FROZEN[a.arm])
    if not os.path.exists(path) or not os.path.exists(VARIANTS):
        raise SystemExit(f"DEV2 is closed: {a.arm} has no frozen prompt set ({path}); an arm that stopped in development "
                         "is never run on DEV2 (§A9.2)")
    if prompts != os.path.realpath(path):
        raise SystemExit(f"DEV2 runs only the frozen file {path}")
    with open(VARIANTS, encoding="utf-8") as f:
        variants = json.load(f)
    name = {"DREAM2": "a9-dream2", "NULL2": "a9-null2", "NULL2-ctl": "a9-dream2", "LLMQ2": "a9-llmq2"}[a.arm]
    flags = variants[name]["search"]
    if flags[flags.index("--cube-gate") + 1] != a.gate:
        raise SystemExit(f"the frozen gate of {name} is {flags[flags.index('--cube-gate') + 1]}, not {a.gate}")
    return name


def shim(path):
    """Build the clock shim once (gcc), next to the binary."""
    if not os.path.exists(path):
        subprocess.run(["gcc", "-shared", "-fPIC", "-O2", "-o", path, SHIM_SRC, "-ldl"], check=True)
    return path


def snapshot(url):
    s = llm_device_snapshot(url)
    try:
        s["load_avg"] = list(os.getloadavg())
    except OSError:
        s["load_avg"] = None
    s["local_date"] = datetime.date.today().isoformat()
    return s


def model_devices(snap, model):
    return [m.get("device") for m in snap.get("ollama_ps") or [] if m.get("name") == model]


def config_model(path):
    if not path:
        return None
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("model") and "=" in line:
                return line.split("=", 1)[1].strip().strip('"')
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("split", choices=sorted(SPLITS))
    ap.add_argument("arm", choices=ARMS)
    ap.add_argument("--name", required=True)
    ap.add_argument("--prompts", help="the prompt-set file (all arms but A0)")
    ap.add_argument("--gate", choices=["a5", "a5-tight"], default="a5")
    ap.add_argument("--config", required=True, help="the [llm] TOML (A0 too, as A7)")
    ap.add_argument("--sage-bin", required=True)
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--ollama-url", default="http://localhost:11434")
    ap.add_argument("--keep-sandbox", action="store_true")
    ap.add_argument("--dream-timeout", type=int, default=28800)
    ap.add_argument("--reference", help="DEV2 only: the A0 run for --reference")
    a, extra = ap.parse_known_args()
    for p in (a.prompts, a.config, a.sage_bin, a.out_dir, a.reference):
        if p and os.path.realpath(p).startswith(SEALED):
            raise SystemExit("A9's wrapper never runs on ~/sage-eval-sealed")
    if a.arm != "A0" and not a.prompts:
        ap.error("every arm but A0 needs --prompts")
    prompts = os.path.realpath(a.prompts) if a.prompts else None
    dream, search, hflags = arm_flags(a.arm, prompts, a.gate)
    variant = None
    if a.split == "dev2":
        # DEV2 opens only after the freeze (§A9.2), and only for a frozen arm with its frozen file and gate,
        # through eval/research2/a9-variants.json (§A9.6).
        variant = check_frozen_dev2(a, prompts)
        if a.arm != "A0" and not a.reference:
            ap.error("a DEV2 arm needs --reference (the DEV2 A0 run)")
    split_dir, prefix = SPLITS[a.split]
    os.makedirs(a.out_dir, exist_ok=True)
    out = os.path.join(a.out_dir, a.name + ".json")
    if os.path.exists(out):
        raise SystemExit(f"{out} exists: a run id is used once (repeat an invalid run under a new file name, recorded)")
    cmd = [sys.executable, os.path.join(HERE, "a9_harness.py"), "--inner", a.split, prefix,
           "--split-dir", os.path.join(os.path.dirname(EVAL), split_dir), "--sage-bin", os.path.realpath(a.sage_bin),
           "--config", os.path.realpath(a.config), "--no-model-cache", "--dream-timeout", str(a.dream_timeout), "--out", out]
    if a.split == "rd":
        cmd += ["--ks", "5,10"]
    cmd += hflags
    if variant:
        cmd = [sys.executable, os.path.join(HERE, "run_eval2.py"), "--split-dir", os.path.join(os.path.dirname(EVAL), split_dir),
               "--sage-bin", os.path.realpath(a.sage_bin), "--config", os.path.realpath(a.config), "--ollama-url", a.ollama_url,
               "--sandbox-prefix", prefix, "--no-model-cache", "--dream-timeout", str(a.dream_timeout), "--out", out,
               "--variant-map", VARIANTS, "--variant", variant] + hflags
        if a.reference:
            cmd += ["--reference", os.path.realpath(a.reference)]
    elif a.split == "dev2":
        cmd = [sys.executable, os.path.join(HERE, "run_eval2.py"), "--split-dir", os.path.join(os.path.dirname(EVAL), split_dir),
               "--sage-bin", os.path.realpath(a.sage_bin), "--config", os.path.realpath(a.config), "--ollama-url", a.ollama_url,
               "--sandbox-prefix", prefix, "--no-model-cache", "--dream-timeout", str(a.dream_timeout), "--out", out]
    else:
        cmd += [f"--search-arg={x}" for x in search]
        cmd += [f"--dream-arg={x}" for x in (dream or [])]
    if a.keep_sandbox:
        cmd.append("--keep-sandbox")
    cmd += [x for x in extra if x != "--"]
    days = (datetime.date.today() - PIN_DATE).days
    env = dict(os.environ)
    env["LD_PRELOAD"] = shim(os.path.join(os.path.dirname(os.path.realpath(a.sage_bin)), "shift_clock.so"))
    env["SHIFT_SECONDS"] = str(86400 * days)
    model = config_model(a.config)
    rec = OrderedDict([("name", a.name), ("split", a.split), ("arm", a.arm), ("prompts", prompts), ("gate", a.gate),
                       ("model", model), ("config", os.path.realpath(a.config)), ("cmd", cmd),
                       ("shift_seconds", 86400 * days), ("before", snapshot(a.ollama_url))])
    t = time.time()
    rc = subprocess.run(cmd, env=env).returncode
    rec["seconds"] = round(time.time() - t, 3)
    rec["rc"] = rc
    rec["after"] = snapshot(a.ollama_url)
    rec["crossed_midnight"] = rec["before"]["local_date"] != rec["after"]["local_date"]
    devs = model_devices(rec["before"], model) + model_devices(rec["after"], model)
    rec["model_devices"] = devs
    rec["valid_device"] = all(d == "gpu" for d in devs)
    with open(os.path.join(a.out_dir, a.name + ".device.json"), "w", encoding="utf-8") as f:
        json.dump(rec, f, indent=2)
        f.write("\n")
    if not rec["valid_device"]:
        print(f"a9_harness: {model} was not fully on the GPU in a record ({devs}): the run is invalid (§A9.3)", file=sys.stderr)
    if rec["crossed_midnight"]:
        print("a9_harness: the run crossed local midnight: check every note's date (§A9.6)", file=sys.stderr)
    sys.exit(rc)


def inner():
    """The harness itself, with A9's sandbox prefix (as a7_harness.py, for 'sage-r5d-')."""
    which, prefix = sys.argv[2], sys.argv[3]
    if "/" in prefix or not prefix.startswith("sage-r5d-"):
        raise SystemExit("the prefix must be a plain name starting with 'sage-r5d-'")
    sys.path.insert(0, EVAL)
    sys.path.insert(0, os.path.join(EVAL, "research"))
    if which == "rd":
        import run_research_eval as m
        sys.argv = [os.path.join(EVAL, "research", "run_research_eval.py")] + sys.argv[4:]
        m.SANDBOX_PREFIX = prefix
        m.main()
        return
    import tempfile
    import run_eval as m
    sys.argv = [os.path.join(EVAL, "run_eval.py")] + sys.argv[4:]

    def make_sandbox(model_cache):
        real = os.path.realpath(tempfile.mkdtemp(prefix=prefix, dir="/tmp"))
        if not os.path.basename(real).startswith(prefix) or not real.startswith("/tmp/"):
            raise SystemExit(f"refusing to use sandbox {real}")
        if m.under(real, os.path.expanduser("~/.sage")):
            raise SystemExit("sandbox resolved inside ~/.sage; refusing")
        os.symlink(real, os.path.join(real, ".sage"))
        if model_cache:
            raise SystemExit("A9 runs use --no-model-cache")
        return real

    m.make_sandbox = make_sandbox
    m.main()


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--inner":
        inner()
    else:
        main()
