#!/usr/bin/env python3
"""A local mock of the Anthropic Messages API streaming endpoint, for PC tests
of the phone's Claude app (os/linux/tui/src/apps/claude, design section 4).

    claude-mock.py [--port N]     (0 = any free port; prints "listening PORT")
    claude.conf:  api_key=test-key  api_url=http://127.0.0.1:PORT

POST /v1/messages checks what the real API needs (the four headers, the key
"test-key", stream true, adaptive thinking, no temperature/top_p/top_k/
budget_tokens, the last message from the user) and answers 400/401 otherwise.
What it streams is chosen by the first word of the last user message
(or "mock NAME", the same as "mock:NAME", which a keypad can type):

    mock:normal      thinking deltas, then text in three parts, end_turn
    mock:slow        text a part every 0.4 s (for Stop)
    mock:maxtokens   some text, stop_reason max_tokens
    mock:refusal     some text, stop_reason refusal with stop_details
    mock:429         the first request: 429 + retry-after: 1; then normal
    mock:529         the first request: 529 overloaded_error; then normal
    mock:529always   always 529
    mock:errorevent  the first request: 200, then an overloaded_error event; then normal
    mock:drop        some text, then the connection is cut mid-stream
    anything else    normal

GET /stats -> {"requests": N, "by": {"mock:normal": n, ...}} counts requests.
"""
import argparse
import json
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY = "test-key"
LOCK = threading.Lock()
STATS = {"requests": 0, "by": {}}


def sse(event, data):
    return ("event: %s\ndata: %s\n\n" % (event, json.dumps(data))).encode()


def start(model):
    return sse("message_start", {"type": "message_start", "message": {
        "id": "msg_mock", "type": "message", "role": "assistant", "model": model, "content": [],
        "stop_reason": None, "usage": {"input_tokens": 10, "output_tokens": 1}}})


def block_start(i, kind):
    b = {"type": "thinking", "thinking": ""} if kind == "thinking" else {"type": "text", "text": ""}
    return sse("content_block_start", {"type": "content_block_start", "index": i, "content_block": b})


def delta(i, kind, s):
    d = {"type": "thinking_delta", "thinking": s} if kind == "thinking" else {"type": "text_delta", "text": s}
    return sse("content_block_delta", {"type": "content_block_delta", "index": i, "delta": d})


def block_stop(i):
    return sse("content_block_stop", {"type": "content_block_stop", "index": i})


def finish(reason, details=None):
    d = {"stop_reason": reason, "stop_sequence": None}
    if details:
        d["stop_details"] = details
    return sse("message_delta", {"type": "message_delta", "delta": d, "usage": {"output_tokens": 12}}) + \
        sse("message_stop", {"type": "message_stop"})


PING = sse("ping", {"type": "ping"})


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def reply(self, code, obj, extra=()):
        b = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(b)))
        for k, v in extra:
            self.send_header(k, v)
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(b)
        self.close_connection = True

    def err(self, code, kind, msg, extra=()):
        self.reply(code, {"type": "error", "error": {"type": kind, "message": msg}}, extra)

    def chunk(self, b):
        self.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n")
        self.wfile.flush()

    def do_GET(self):
        if self.path == "/stats":
            with LOCK:
                return self.reply(200, STATS)
        self.err(404, "not_found_error", "no such route")

    def do_POST(self):
        n = int(self.headers.get("content-length", "0"))
        raw = self.rfile.read(n)
        if self.path != "/v1/messages":
            return self.err(404, "not_found_error", "no such route")
        try:
            body = json.loads(raw)
        except ValueError:
            return self.err(400, "invalid_request_error", "body is not JSON")
        try:
            text = body["messages"][-1]["content"]
        except (KeyError, IndexError, TypeError):
            text = ""
        words = text.split() if isinstance(text, str) else []
        if len(words) >= 2 and words[0].lower() == "mock":
            words = ["mock:" + words[1].lower()] + words[2:]
        first = words[0] if words else ""
        name = first if first.startswith("mock:") else "mock:normal"
        with LOCK:
            STATS["requests"] += 1
            seen = STATS["by"][name] = STATS["by"].get(name, 0) + 1
        if self.headers.get("x-api-key") != KEY:
            return self.err(401, "authentication_error", "invalid x-api-key")
        if self.headers.get("anthropic-version") != "2023-06-01":
            return self.err(400, "invalid_request_error", "anthropic-version header missing or wrong")
        if self.headers.get("anthropic-beta") != "server-side-fallback-2026-07-01":
            return self.err(400, "invalid_request_error", "anthropic-beta header missing or wrong")
        if "application/json" not in (self.headers.get("content-type") or ""):
            return self.err(400, "invalid_request_error", "content-type must be application/json")
        bad = self.check(body)
        if bad:
            return self.err(400, "invalid_request_error", bad)

        model = body["model"]

        if name == "mock:429" and seen == 1:
            return self.err(429, "rate_limit_error", "Rate limited, try again", [("retry-after", "1")])
        if name == "mock:529" and seen == 1 or name == "mock:529always":
            return self.err(529, "overloaded_error", "Overloaded")

        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.send_header("transfer-encoding", "chunked")
        self.send_header("connection", "close")
        self.end_headers()
        self.close_connection = True
        self.chunk(start(model) + PING)
        if name == "mock:errorevent" and seen == 1:
            self.chunk(sse("error", {"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}))
            return self.end()
        if name == "mock:refusal":
            self.chunk(block_start(0, "text") + delta(0, "text", "I can't h"))
            self.chunk(block_stop(0) + finish("refusal", {"type": "refusal", "category": "other", "explanation": "declined"}))
            return self.end()
        thinking = name in ("mock:normal", "mock:slow", "mock:maxtokens", "mock:529", "mock:429", "mock:errorevent")
        i = 0
        if thinking:
            self.chunk(block_start(0, "thinking") + delta(0, "thinking", "Let me think. ") + delta(0, "thinking", "Done."))
            self.chunk(block_stop(0))
            i = 1
        self.chunk(block_start(i, "text"))
        if name == "mock:drop":
            self.chunk(delta(i, "text", "Part one, "))
            time.sleep(0.2)
            self.wfile.flush()
            # cut: no more chunks, no terminating chunk, connection closed
            self.connection.shutdown(2)
            return
        if name == "mock:maxtokens":
            self.chunk(delta(i, "text", "A long answer that gets cut o"))
            self.chunk(block_stop(i) + finish("max_tokens"))
            return self.end()
        if name == "mock:slow":
            parts = ["Slow ", "answer ", "one ", "word ", "at ", "a ", "time ", "so ", "Stop ", "can ", "land."]
        else:
            parts = ["Hello from the mock", ", in three", " parts."]
        for p in parts:
            self.chunk(delta(i, "text", p))
            if name == "mock:slow":
                time.sleep(0.4)
        self.chunk(block_stop(i) + finish("end_turn"))
        self.end()

    def end(self):
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()

    @staticmethod
    def check(b):
        for k in ("temperature", "top_p", "top_k"):
            if k in b:
                return "%s is not accepted" % k
        t = b.get("thinking")
        if t != {"type": "adaptive"}:
            return "thinking must be {\"type\":\"adaptive\"}"
        if "budget_tokens" in json.dumps(b):
            return "budget_tokens is not accepted"
        if b.get("stream") is not True:
            return "stream must be true"
        if not isinstance(b.get("max_tokens"), int):
            return "max_tokens is required"
        if b.get("fallbacks") != "default" or b.get("cache_control") != {"type": "ephemeral"}:
            return "fallbacks/cache_control missing"
        if not isinstance(b.get("output_config", {}).get("effort"), str):
            return "output_config.effort missing"
        m = b.get("messages")
        if not m or m[0]["role"] != "user" or m[-1]["role"] != "user":
            return "messages must start and end with a user turn (no prefill)"
        for a, c in zip(m, m[1:]):
            if a["role"] == c["role"]:
                return "messages must alternate"
        if any(not isinstance(x.get("content"), str) or not x["content"].strip() for x in m):
            return "empty message content"
        return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=8099)
    a = ap.parse_args()
    srv = ThreadingHTTPServer(("127.0.0.1", a.port), H)
    srv.daemon_threads = True
    print("listening %d" % srv.server_address[1])
    sys.stdout.flush()
    srv.serve_forever()


if __name__ == "__main__":
    main()
