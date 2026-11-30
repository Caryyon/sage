# SAGE Documentation

## Using SAGE (v0.7)
- [README](../README.md) — what SAGE is, quick start, commands, builds, privacy
- [Getting started](GETTING_STARTED.md) — install, learn your files, ask, connect an LLM
- [`sage chat`](chat.md) — chat with what SAGE has learned, cited or "I don't know"
- [`sage mcp`](mcp.md) — SAGE as the memory of Claude Code, Claude Desktop, Cursor and other MCP clients
- [Specialists](specialists.md) — ready-made knowledge packs of curated facts (`sage specialist`)
- [Troubleshooting](troubleshooting.md)
- [`config.example.toml`](../config.example.toml) — every config section, with `[llm]` and `[mcp]` examples
- [Bundled models](../models/README.md) — the embedder and reranker a release build compiles in

## Design and evaluation
- [v0.7 design](v0.7-learning-design.md) — the contract for v0.7: architecture, decisions, the Memory Cube research track
- [Evaluation](../eval/README.md) — dev split, sealed test split, the harness and its CLI JSON contract
- [v0.7 tuning log](../eval/results/tuning-v0.7.md) — fusion, reranker and abstention experiments on the dev split

## v0.6-era and research (historical)
These describe the v0.6 NCA grid, the peer-to-peer node and research code. They are kept for
reference; the NCA code builds only with `--features research`, and the node commands are
experimental.
- [NCA Brain](architecture/nca-brain.md), [Mesh Network](architecture/mesh-network.md),
  [Query Routing](architecture/query-routing.md)
- [REST API](api/rest.md) (`sage-api`, in front of a running `sage node`)
- [Install (v0.6)](getting-started/install.md), [Offline mode (v0.6)](getting-started/offline.md),
  [Contributing (v0.6)](getting-started/contributing.md)
- [Tutorials (v0.6)](tutorial/), [ARCHITECTURE.md](ARCHITECTURE.md), [API.md](API.md),
  [DISTRIBUTED.md](DISTRIBUTED.md), [KNOWLEDGE_LOOP.md](KNOWLEDGE_LOOP.md),
  [NCA_INFERENCE.md](NCA_INFERENCE.md), [TRAINING_RESULTS.md](TRAINING_RESULTS.md)
- [v0.6.0 architecture](v0.6.0-architecture.md), [rev 2](v0.6.0-architecture-rev2.md),
  [v0.6.0 plan](v0.6.0-the-actual-plan.md)

The examples in `examples/` (`cargo run --example NAME`) use the v0.6 knowledge grid.

## Contributing
See [CONTRIBUTING.md](../CONTRIBUTING.md) for contribution guidelines.

## Project Links
- [ROADMAP.md](../ROADMAP.md) — Current status and future direction
- [CHANGELOG.md](../CHANGELOG.md) — Release history
