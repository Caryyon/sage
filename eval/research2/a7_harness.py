#!/usr/bin/env python3
"""Amendment A7's runner for the two older harnesses with A7's sandbox prefix (§A7.12).

eval/research/run_research_eval.py and eval/run_eval.py take no --sandbox-prefix; this shim
imports the harness, gives it a /tmp/<prefix>XXXX sandbox (HOME = SAGE_HOME, '.sage -> .', the
same checks) and runs its main() with the remaining arguments. Nothing else changes: scoring,
flags and output are the harness's own. Python 3, stdlib only.

    python3 eval/research2/a7_harness.py rd sage-r4d-rd- --split-dir eval/research/dev ...
    python3 eval/research2/a7_harness.py v7 sage-r4d-v7- --split-dir eval/dev ...
"""
import os
import sys
import tempfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
EVAL = os.path.dirname(HERE)
sys.path.insert(0, EVAL)
sys.path.insert(0, os.path.join(EVAL, "research"))


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("rd", "v7"):
        raise SystemExit("usage: a7_harness.py rd|v7 PREFIX HARNESS-ARGS...")
    which, prefix = sys.argv[1], sys.argv[2]
    if "/" in prefix or not prefix.startswith("sage-r4d-"):
        raise SystemExit("the prefix must be a plain name starting with 'sage-r4d-'")
    if which == "rd":
        import run_research_eval as m
        sys.argv = [os.path.join(EVAL, "research", "run_research_eval.py")] + sys.argv[3:]
        m.SANDBOX_PREFIX = prefix
        m.main()
        return
    import run_eval as m
    sys.argv = [os.path.join(EVAL, "run_eval.py")] + sys.argv[3:]

    def make_sandbox(model_cache):
        real = os.path.realpath(tempfile.mkdtemp(prefix=prefix, dir="/tmp"))
        if not os.path.basename(real).startswith(prefix) or not real.startswith("/tmp/"):
            raise SystemExit(f"refusing to use sandbox {real}")
        if m.under(real, os.path.expanduser("~/.sage")):
            raise SystemExit("sandbox resolved inside ~/.sage; refusing")
        os.symlink(real, os.path.join(real, ".sage"))
        if model_cache:
            mc = os.path.realpath(model_cache)
            if m.under(mc, os.path.expanduser("~/.sage")):
                raise SystemExit("--model-cache must not be inside ~/.sage")
            for sub, link in (("models", "models"), ("dotcache", ".cache"), ("fastembed_cwd", ".fastembed_cache")):
                os.makedirs(os.path.join(mc, sub), exist_ok=True)
                os.symlink(os.path.join(mc, sub), os.path.join(real, link))
        return real

    m.make_sandbox = make_sandbox
    m.main()


if __name__ == "__main__":
    main()
