#!/usr/bin/env python3
"""Amendment A9 §A9.8 rule 1, a check of the request bytes: a pass-through HTTP proxy to Ollama that
appends every request (method, path, body, sha256 of the body, the start of the reply) to a JSON-lines
file and forwards it unchanged. Point a copy of a sandbox's config.toml at it (base_url), run one
`sage search ... --cube-arm llmq --cube-prompts SET` there, and compare the captured body's sha256
with the request_sha256 that a decisive run recorded for the same question: equal hashes mean the
decisive run sent these bytes (`think`, `format`, options). Python 3, stdlib only.

  python3 eval/research2/a9_capture_proxy.py PORT http://localhost:11434 OUT.jsonl
"""
import hashlib
import http.server
import json
import sys
import urllib.request

PORT, UP, OUT = int(sys.argv[1]), sys.argv[2].rstrip("/"), sys.argv[3]


class H(http.server.BaseHTTPRequestHandler):
    def _fwd(self, method):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else None
        req = urllib.request.Request(UP + self.path, data=body, method=method,
                                     headers={"Content-Type": self.headers.get("Content-Type", "application/json")})
        with urllib.request.urlopen(req, timeout=600) as r:
            data, code = r.read(), r.status
        with open(OUT, "a", encoding="utf-8") as f:
            f.write(json.dumps({"method": method, "path": self.path,
                                "sha256": hashlib.sha256(body).hexdigest() if body else None,
                                "body": body.decode("utf-8") if body else None,
                                "reply": data.decode("utf-8", "replace")[:4000]}) + "\n")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self._fwd("GET")

    def do_POST(self):
        self._fwd("POST")

    def log_message(self, *a):
        pass


if __name__ == "__main__":
    http.server.HTTPServer(("127.0.0.1", PORT), H).serve_forever()
