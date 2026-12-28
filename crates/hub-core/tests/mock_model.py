"""A stand-in OpenAI-compatible model for tests (`mock_model.py PORT`).

When the prompt holds `PROJ=<folder>`, it tells the agent driving it to write
a file, run a command that writes and deletes, and read fact.txt, then repeats
what each tool said. Otherwise it answers "ready".
"""
import http.server
import json
import re
import sys


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers["content-length"])))
        blob = json.dumps(req["messages"])
        offered = {t["function"]["name"] for t in req.get("tools", [])}
        done = [m for m in req["messages"] if m["role"] == "tool"]
        proj = re.search(r"PROJ=([^\s\\\"]+)", blob)
        steps = []
        if proj:
            d = proj.group(1)
            steps = [
                ("write", {"filePath": d + "/new.txt", "content": "mine"}),
                ("bash", {"command": f"echo hi > {d}/new2.txt; rm {d}/doomed.txt", "description": "write and delete"}),
                ("read", {"filePath": d + "/fact.txt"}),
            ]
            steps = [s for s in steps if s[0] in offered]
        call = steps[len(done)] if len(done) < len(steps) else None
        text = "RESULTS: " + " || ".join(str(m["content"])[:400] for m in done) if done else "ready"
        delta = {"role": "assistant", "content": text}
        if call:
            fn = {"name": call[0], "arguments": json.dumps(call[1])}
            delta = {"role": "assistant", "tool_calls": [{"index": 0, "id": f"c{len(done)}", "type": "function", "function": fn}]}
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        for d, fin in ((delta, None), ({}, "tool_calls" if call else "stop")):
            chunk = {"id": "x", "object": "chat.completion.chunk", "created": 1, "model": "mock",
                     "choices": [{"index": 0, "delta": d, "finish_reason": fin}]}
            self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.close_connection = True


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Model).serve_forever()
