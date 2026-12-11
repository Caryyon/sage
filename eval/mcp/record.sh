#!/bin/sh
# Run an MCP stdio server and keep a copy of the protocol traffic:
#   record.sh <log prefix> <command> [args...]
# appends what the client sent to <prefix>.in and what the server answered to <prefix>.out
# (one JSON-RPC message per line); the server's stderr passes through. Used by
# conformance.mjs and claude_code_e2e.sh to see the handshake a client really performs.
log=$1
shift
tee -a "$log.in" | "$@" | tee -a "$log.out"
