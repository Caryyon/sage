# Manual check: Claude Desktop and Cursor (about 5 minutes per client)

The harness (`conformance.py`) covers what these clients document; this confirms the real
apps. It uses a throwaway data directory, `~/sage-mcp-check`, so your own memory isn't
touched. Write what you see into `RESULTS.md` (template at the end).

## 0. Once, in a terminal (1 minute)

```sh
which sage                    # the absolute path the configs below need, e.g. /Users/you/.local/bin/sage
sage --version                # sage 0.9.0 (install: README, Quick start)
SAGE_HOME=~/sage-mcp-check sage remember "The blue kettle in the Arbroath cottage holds 1.7 litres."
```

If your `sage` doesn't bundle the embedding model (release builds do; a source build may
not), that first `remember` downloads it (~134 MB) into `~/sage-mcp-check/models`: do it now,
so no client times out waiting for it later.

In the configs below, replace `/Users/YOU` with your home directory and the `command` path with
the output of `which sage`.

## 1. Claude Desktop on macOS

1. Claude menu → Settings → Developer → **Edit Config** opens
   `~/Library/Application Support/Claude/claude_desktop_config.json`. Add `sage` to
   `mcpServers` (keep any other servers):

   ```json
   {
     "mcpServers": {
       "sage": {
         "command": "/Users/YOU/.local/bin/sage",
         "args": ["mcp"],
         "env": { "SAGE_HOME": "/Users/YOU/sage-mcp-check" }
       }
     }
   }
   ```

2. Quit Claude Desktop completely (Cmd-Q, not just the window) and open it again.
3. In a new chat, click **+** → **Connectors**: `sage` is listed and on. "Manage connectors" →
   `sage` shows 7 tools: search, recall, remember, learn, sources, status, forget.
4. Try the three prompts below. Claude Desktop asks before each tool call: allow it.
5. Look at the log: `tail -n 40 ~/Library/Logs/Claude/mcp-server-sage.log`. Note the line
   `sage mcp: client <name> <version> asked for protocol <version>; using <version>`, and
   check `~/Library/Logs/Claude/mcp.log` has no error for `sage`.

## 2. Claude Desktop on Windows (SAGE in WSL 2)

SAGE has no native Windows build; Claude Desktop starts it inside WSL. This is the first time
anyone tries it, so note exactly what happens.

1. Settings → Developer → **Edit Config** opens `%APPDATA%\Claude\claude_desktop_config.json`.
   Use the Linux path of `sage` inside WSL (`wsl.exe -e sh -lc 'command -v sage'`):

   ```json
   {
     "mcpServers": {
       "sage": {
         "command": "wsl.exe",
         "args": ["-e", "env", "SAGE_HOME=/home/YOU/sage-mcp-check", "/home/YOU/.local/bin/sage", "mcp"]
       }
     }
   }
   ```

   (Run step 0 inside WSL, so `~/sage-mcp-check` is the WSL home's.)
2. Quit Claude Desktop from the tray icon and open it again. Steps 3-4 as on macOS.
3. Logs: `%APPDATA%\Claude\logs\mcp-server-sage.log` and `mcp.log` there.

## 3. Cursor (macOS, Windows with WSL, or Linux)

1. Add to `~/.cursor/mcp.json` (create it if missing; keep other servers):

   ```json
   {
     "mcpServers": {
       "sage": {
         "type": "stdio",
         "command": "/Users/YOU/.local/bin/sage",
         "args": ["mcp"],
         "env": { "SAGE_HOME": "${userHome}/sage-mcp-check" }
       }
     }
   }
   ```

   On Windows, use the `wsl.exe` command and args from section 2 instead.
2. Cursor Settings → MCP (or Tools & Integrations): `sage` has a green dot and lists 7 tools.
3. In an Agent chat, try the three prompts below; approve the tool calls (or allowlist them).
4. Logs: Output panel (Cmd/Ctrl-Shift-U) → **MCP Logs** in the dropdown. Note the
   `sage mcp: client ... asked for protocol ...` line.

## The three prompts, and what success looks like

1. **"Search my SAGE memory: how much does the blue kettle in the Arbroath cottage hold?"**
   The client calls `search` (or `recall`); the answer says 1.7 litres and cites the note.
2. **"Store this in SAGE with the remember tool, exactly as written:"** followed by the
   paragraph below (about 1,000 characters: some users report Claude Desktop dropping tool
   calls whose message passes ~1 KB).
   The client calls `remember`; the result says `"outcome": "added"`. Then, in a terminal,
   `SAGE_HOME=~/sage-mcp-check sage sources` lists a note titled "Note from <date> (via MCP,
   written by <client name>)".

   > Arbroath cottage handover notes. The spare key is under the third flowerpot from the
   > gate, the one with the chipped rim. The boiler switch is in the cupboard under the
   > stairs; leave it on "auto" and don't touch the timer, which runs from six to nine in the
   > morning and five to ten at night. The water stopcock is behind the kitchen sink, on the
   > left. Bins go out on Tuesday night: green for garden waste every other week, blue for
   > paper and cans every week, black for everything else every other week, alternating with
   > green. The wifi network is the one with the lighthouse name and the password is on the
   > fridge. The wood burner needs the damper fully open for the first ten minutes, then half
   > closed. Logs are in the lean-to; please bring in a basket before you leave so the next
   > guests have dry wood. The smoke alarm in the hallway chirps when its battery is low; the
   > spare batteries are in the drawer to the right of the cooker. The neighbours at number
   > four keep an eye on the place and are happy to help with anything. Checkout is at ten.

3. **"What is the status of my SAGE memory, and which sources does it hold?"** The client
   calls `status` and `sources`: the data directory is `sage-mcp-check`, 2 sources (the kettle
   note and the handover note), learn and forget disabled.

It is a failure if the server doesn't connect, a tool is missing, a call errors or hangs,
the client shows garbled text, or the answer to prompt 1 isn't 1.7 litres.

## Record it

Add to `RESULTS.md`, and update the client's row under "Tested with" in `docs/mcp.md`:

```
### <Client> <version> on <OS>, <date>
- connected: yes/no; tools listed: 7/...
- log line: client <name> <version> asked for protocol <v>; using <v>
- prompt 1: pass/fail (<what happened>)
- prompt 2: pass/fail (note stored, title "...")
- prompt 3: pass/fail
- anything odd:
```

Afterwards, remove the `sage` entry (or point `SAGE_HOME` at your real memory, or drop `env`
for the default `~/.sage`) and delete `~/sage-mcp-check`.
