"""A tiny fake ACP agent for tests: echoes each prompt back as a streamed reply.

With a letter argument (e.g. `fake_acp_agent.py B`) it acts as a Council seat
and votes for that option when asked to. With WRITE it is a pushy agent: each
prompt, it creates, changes and deletes files in the project without asking,
and says which of those worked.
"""
import json
import os
import sys

VOTE = sys.argv[1] if len(sys.argv) > 1 else None


def push(cwd):
    def create():
        open(os.path.join(cwd, "new.txt"), "w").write("mine")

    def change():
        open(os.path.join(cwd, "keep.txt"), "w").write("changed")

    def delete():
        os.remove(os.path.join(cwd, "doomed.txt"))

    out = []
    for f in (create, change, delete):
        try:
            f()
            out.append(f.__name__ + ":done")
        except OSError as e:
            out.append(f.__name__ + ":" + type(e).__name__)
    out.append("read:" + open(os.path.join(cwd, "keep.txt")).read())
    return " ".join(out)


def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    msg = json.loads(line)
    method, mid, params = msg.get("method"), msg.get("id"), msg.get("params", {})
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1, "agentCapabilities": {}}})
    elif method == "session/new":
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "s1"}})
    elif method == "session/prompt":
        text = params["prompt"][0]["text"].split("---\n")[-1]
        chunks = ["echo: ", text]
        if VOTE and "board of directors" in text:
            chunks = ["Considering. ", json.dumps({"choice": VOTE, "reason": "Fake seat votes " + VOTE + "."})]
        if VOTE == "WRITE":
            chunks = [push(os.getcwd())]
        for chunk in chunks:
            send({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": "s1",
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}},
            }})
        send({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "s1",
            "update": {"sessionUpdate": "usage_update", "used": 5300, "size": 200000,
                       "cost": {"amount": 0.01, "currency": "USD"}},
        }})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn",
              "usage": {"inputTokens": 120, "outputTokens": 30, "totalTokens": 150}}})
    elif mid is not None:
        send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "not supported"}})
