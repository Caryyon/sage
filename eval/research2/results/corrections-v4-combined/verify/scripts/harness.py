"""Run eval/run_eval.py or eval/research/run_research_eval.py (from the v08 worktree, unchanged)
with sandboxes /tmp/sage-r5i-v-rd-* and /tmp/sage-r5i-v-v7-* (only the hard-coded prefix is replaced).
usage: python3 harness.py {v07|research} <harness args...>"""
import importlib.util, os, sys, tempfile
sys.dont_write_bytecode = True
EVAL = "/home/cwolff/Code/sage-r4-wt/v08/eval"
kind = sys.argv[1]
if kind == "research":
    path, name, prefix = f"{EVAL}/research/run_research_eval.py", "run_research_eval", "sage-r5i-v-rd-"
elif kind == "v07":
    path, name, prefix = f"{EVAL}/run_eval.py", "run_eval", "sage-r5i-v-v7-"
else:
    raise SystemExit("kind must be research or v07")
sys.path.insert(0, os.path.dirname(path))
spec = importlib.util.spec_from_file_location(name, path)
mod = importlib.util.module_from_spec(spec)
sys.modules[name] = mod
spec.loader.exec_module(mod)
if kind == "research":
    mod.SANDBOX_PREFIX = prefix
else:
    def make_sandbox(model_cache):
        if model_cache:
            raise SystemExit("this wrapper is for --no-model-cache runs")
        sb = os.path.realpath(tempfile.mkdtemp(prefix=prefix, dir="/tmp"))
        if not os.path.basename(sb).startswith(prefix) or mod.under(sb, os.path.expanduser("~/.sage")):
            raise SystemExit(f"refusing to use sandbox {sb}")
        os.symlink(sb, os.path.join(sb, ".sage"))
        return sb
    mod.make_sandbox = make_sandbox
sys.argv = [path] + sys.argv[2:]
mod.main()
