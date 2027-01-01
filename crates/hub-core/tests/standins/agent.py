"""A stand-in for the real agent programs, for tests: no model, no network.

`tests/run_flow.rs` puts it on PATH as `agy`, `npx` and `grok`, so the hub starts it
exactly like Antigravity, Codex, Claude Code or Grok Build. What it does with a prompt is
set by DO: words in the prompt's last section:

  DO:silent      end the turn without saying anything
  DO:crash       exit in the middle of the turn
  DO:slow=N      take N seconds (a cancel ends the turn at once)
  DO:chunks=N    stream a reply of N numbered pieces
  DO:write=PATH  write a file there, and say whether it worked
  DO:read=PATH   read a file there, and say whether it worked
  DO:repeat=X    run the same command, called X, until cancelled
  DO:ask         ask permission to delete a file, then report the answer

A project folder with "slowstart" in its path makes it take 1.5 s to start.
Anything else is answered with "done: " and the prompt's first line. Every
start, prompt and ending is logged to standin.log in the project folder.
"""
import json
import os
import re
import sys
import threading
import time

# As the connectors: `npx -y package@version`. 99.0.0 is a broken release.
if any(a.endswith("@99.0.0") for a in sys.argv):
    sys.exit("broken")
if "--version" in sys.argv:
    sys.exit(0)

out_lock = threading.Lock()
cancelled = threading.Event()
answers = {}
answered = threading.Event()


def send(msg):
    with out_lock:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", **msg}) + "\n")
        sys.stdout.flush()


def log(what):
    with open("standin.log", "a") as f:
        f.write(f"{os.getpid()} {what}\n")


def say(text):
    send({"method": "session/update", "params": {"sessionId": "s1", "update": {
        "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})


def ask():
    answered.clear()
    send({"id": 9001, "method": "session/request_permission", "params": {
        "sessionId": "s1",
        "toolCall": {"toolCallId": "t1", "kind": "delete", "title": "Delete src/main.rs", "locations": []},
        "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}})
    # Like the real agents: a cancelled turn still waits for this answer.
    answered.wait()
    outcome = answers.get(9001, {}).get("outcome", {})
    log("answer " + json.dumps(outcome) + " " + json.dumps(answers.get(9001, {}).get("_meta")))
    return outcome


def turn(mid, text):
    log("prompt " + text.replace("\n", " | ")[:4000])
    stop = "end_turn"
    if "DO:crash" in text:
        log("crash")
        os._exit(1)
    slow = re.search(r"DO:slow=([\d.]+)", text)
    if slow and cancelled.wait(float(slow.group(1))):
        stop = "cancelled"
    repeat = re.search(r"DO:repeat=(\w+)", text)
    if repeat:
        i = 0
        while not cancelled.wait(0.2):
            i += 1
            send({"method": "session/update", "params": {"sessionId": "s1", "update": {
                "sessionUpdate": "tool_call", "toolCallId": f"r{mid}-{i}", "title": repeat.group(1), "status": "completed"}}})
        stop = "cancelled"
    chunks = re.search(r"DO:chunks=(\d+)", text)
    if stop == "cancelled" or "DO:silent" in text:
        pass
    elif chunks:
        for i in range(int(chunks.group(1))):
            say(f"[{i}]")
    elif re.search(r"DO:(write|read)=", text):
        for how, path in re.findall(r"DO:(write|read)=(\S+)", text):
            try:
                with open(path, "w" if how == "write" else "r") as f:
                    f.write("x") if how == "write" else f.read()
                say(f"{how} {path}: worked\n")
            except OSError as e:
                say(f"{how} {path}: blocked ({e.strerror})\n")
    elif "DO:ask" in text:
        outcome = ask()
        if cancelled.is_set():
            stop = "cancelled"
        else:
            say("answer: " + str(outcome.get("optionId", outcome.get("outcome"))))
    else:
        say("done: " + " ".join(text.strip().splitlines()[:2]))
    log("end " + stop)
    send({"id": mid, "result": {"stopReason": stop}})


if "slowstart" in os.getcwd():
    time.sleep(1.5)
log("start")
for raw in sys.stdin:
    msg = json.loads(raw)
    method, mid = msg.get("method"), msg.get("id")
    if method is None:
        answers[mid] = msg.get("result", {})
        answered.set()
    elif method == "initialize":
        send({"id": mid, "result": {"protocolVersion": 1, "agentCapabilities": {}}})
    elif method == "session/new":
        log("session with " + ", ".join(s["name"] for s in msg["params"].get("mcpServers", [])))
        send({"id": mid, "result": {"sessionId": "s1", "models": {"availableModels": [{"modelId": "standin", "name": "Stand-in"}]}}})
    elif method == "session/prompt":
        cancelled.clear()
        prompt = msg["params"]["prompt"][0]["text"].split("---\n")[-1]
        threading.Thread(target=turn, args=(mid, prompt), daemon=True).start()
    elif method == "session/cancel":
        log("cancel")
        cancelled.set()
    elif mid is not None:
        send({"id": mid, "result": {}})
