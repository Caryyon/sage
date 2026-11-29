# Contributing to SAGE

Thank you for your interest! SAGE is built by the community.

## Quick Start

See [docs/getting-started/contributing.md](docs/getting-started/contributing.md) for the full guide — environment setup, project structure, test commands, example authoring, and areas needing help.

## TL;DR

```bash
# Build
cargo build --release

# Test (fast)
cargo test --lib

# Check style
cargo fmt
cargo clippy --all-targets

# Try an example
cargo run --example simple-chat
```

## Product vs research build

The default build is the product: `sage-cli`, `sage-node`, `sage-bootstrap`,
`sage-api`, `sage_chat`, `sage-template`, `sage-curriculum`, `sage-network-server`.
NCA / reservoir / KAN research code (`inference::nca_*`, `reservoir`, `kan`,
`criticality`, `binary_nca`, `attractor_network`, trainers, `miniworld`, `worker`,
`consolidation`, …) and every other binary build only with the `research` feature:

```bash
cargo build --release --features research
cargo test --lib --features research
cargo clippy --all-targets --features research
```

`Cargo.toml` sets `autobins = false` and lists every binary explicitly. A new file in
`src/bin/` needs a `[[bin]]` entry, with `required-features = ["research"]` unless it
is part of the product. In a default build, product commands that need research code
(`sage train language-head`, `sage consolidation train`) print that SAGE was built
without the `research` feature, and the experimental NCA generators are only used by
a research build with `SAGE_EXPERIMENTAL_NCA_LM=1`.

## Data directory and hermetic tests

All SAGE data lives in one directory: `$SAGE_HOME` if set, else `~/.sage`. Build paths
with `sage::paths` (`sage_home()`, `in_home("file")`, `models_dir()`, ...); nothing else
may call `dirs::home_dir()` or read `SAGE_HOME`. For a path in the user's home that is
not SAGE data (a source tree like `~/Code`, another tool's config), use
`sage::paths::user_home_dir()`.

Tests must not touch a developer's real data, call Ollama, or download models:

- A test that reads or writes default paths starts with
  `let dir = tempfile::tempdir().unwrap(); let _home = sage::paths::HomeGuard::new(dir.path());`
  (`crate::paths` inside the library). The override is per thread.
- Use the deterministic hash encoder: `NCAKnowledge::new().offline()`,
  `KnowledgeLoop::new(engine).offline()`, or `EncoderConfig { ollama_url: None, .. }`.
- A test that genuinely needs the network is `#[ignore = "needs network: <why>"]`.

`scripts/check-hermetic.sh` runs the default test suite with `HOME` pointed at an empty
temp dir (and, on Linux, with only loopback networking), then fails if anything was
written there or under your real `~/.sage`.

## Before Contributing

- Read [ARCHITECTURE.md](ARCHITECTURE.md) for system overview
- Read [ROADMAP.md](ROADMAP.md) for current direction
- Open an issue first for large changes
- Write tests for new code
- Update docs if behavior changes

## Areas Needing Help

- **Documentation** — Tutorials, API docs, architecture explainers
- **Examples** — Build something cool, show others how
- **Performance** — Profile and optimize grid operations  
- **Platform support** — WASM, Raspberry Pi optimizations
- **Networking** — libp2p improvements, NAT traversal
- **Tests** — More edge cases, property-based tests

## Community

- **Discord:** https://discord.gg/U999zZUuUV
- **GitHub Issues:** Bug reports, feature requests, discussions
- **Network Dashboard:** https://whatssage.ai/network

## License

MIT — your contributions are yours, the project stays free and open.
