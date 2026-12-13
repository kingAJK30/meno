"""A stand-in for GitHub's release downloads, for testing the install scripts.

    python3 fake_github.py PORT ROOT

Serves ROOT/download/<tag>/<file> as GitHub does, answers /releases/latest with a
redirect to the newest stable tag, and /api/releases[...] with the release list
(newest first). ROOT/releases.json is a list of {"tag_name", "prerelease"}.
"""
import http.server
import json
import os
import sys


class Handler(http.server.SimpleHTTPRequestHandler):
    def releases(self):
        with open(os.path.join(ROOT, "releases.json")) as f:
            return json.load(f)

    def do_GET(self):
        path = self.path.split("?")[0]
        stable = [r for r in self.releases() if not r["prerelease"]]
        if path == "/releases/latest" and stable:
            self.send_response(302)
            self.send_header("Location", f"/releases/tag/{stable[0]['tag_name']}")
            self.end_headers()
        elif path.startswith("/releases/tag/"):
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"a release page")
        elif path == "/api/releases/latest" and stable:
            self.json(stable[0])
        elif path == "/api/releases":
            self.json(self.releases())
        else:
            super().do_GET()

    def json(self, obj):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(obj).encode())

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    ROOT = os.path.abspath(sys.argv[2])
    os.chdir(ROOT)
    http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
