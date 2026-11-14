#!/usr/bin/env python3
"""devlink-mcp: an MCP server (stdio, Python stdlib only) that drives a
WeaverOS phone through wtui's devlink HTTP server (port 4760).

Env:
  DEVLINK_URL    phone address, e.g. http://192.168.7.2:4760 (USB link) or
                 http://<tailnet-ip>:4760 (default http://192.168.7.2:4760)
  DEVLINK_TOKEN  the token from <data>/devlink.token on the phone
                 (Settings > About), or DEVLINK_TOKEN_FILE = a file holding it

Tools: phone_info, list_apps, push_app, run_app, delete_app, press_keys,
screenshot, read_log, go_home. See docs/57-phone-agent.md.
"""

import base64
import json
import os
import re
import sys
import urllib.error
import urllib.request

PROTOCOL = "2025-06-18"
URL = os.environ.get("DEVLINK_URL", "http://192.168.7.2:4760").rstrip("/")


def token():
    t = os.environ.get("DEVLINK_TOKEN", "").strip()
    f = os.environ.get("DEVLINK_TOKEN_FILE")
    if not t and f:
        with open(os.path.expanduser(f)) as fh:
            t = fh.read().strip()
    return t


def call(method, path, body=None, timeout=30):
    """-> (status, content-type, bytes). Network errors raise."""
    req = urllib.request.Request(URL + path, data=body, method=method)
    req.add_header("X-Token", token())
    if body is not None:
        req.add_header("Content-Type", "application/octet-stream")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, r.headers.get("Content-Type", ""), r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type", ""), e.read()


def txt(s, err=False):
    return {"content": [{"type": "text", "text": s}], "isError": err}


def simple(method, path, body=None, timeout=30):
    code, _, b = call(method, path, body, timeout)
    s = b.decode("utf-8", "replace").strip()
    return txt(s if code == 200 else f"HTTP {code}: {s}", code != 200)


NAME = re.compile(r"^[A-Za-z0-9_-]{1,48}$")


def app_name(n):
    n = (n or "").removesuffix(".wasm")
    if not NAME.match(n):
        raise ValueError("app name: letters, digits, - and _ only (max 48)")
    return n


def t_phone_info(a):
    return simple("GET", "/")


def t_list_apps(a):
    return simple("GET", "/apps")


def t_push_app(a):
    path = os.path.expanduser(a["path"])
    with open(path, "rb") as f:
        body = f.read()
    name = app_name(a.get("name") or os.path.basename(path))
    run = a.get("run", True)
    return simple("PUT", f"/{'run' if run else 'apps'}/{name}.wasm", body, 120)


def t_run_app(a):
    return simple("POST", f"/run/{app_name(a['name'])}")


def t_delete_app(a):
    return simple("DELETE", f"/apps/{app_name(a['name'])}.wasm")


def t_press_keys(a):
    keys = a["keys"]
    # devlink sleeps per key (140 ms, 900 ms for a long press, 1 s for _)
    t = 10 + len(keys) * 1.0
    r = simple("POST", "/keys", keys.encode(), t)
    if a.get("screenshot") and not r["isError"]:
        return t_screenshot({"half": a.get("half", False)})
    return r


def t_screenshot(a):
    code, ctype, b = call("GET", "/screen" + ("?half" if a.get("half") else ""))
    if code != 200 or not ctype.startswith("image/png"):
        return txt(f"HTTP {code}: {b.decode('utf-8', 'replace').strip()}", True)
    return {"content": [{"type": "image", "data": base64.b64encode(b).decode(), "mimeType": "image/png"}], "isError": False}


def t_read_log(a):
    code, _, b = call("GET", "/log")
    if code != 200:
        return txt(f"HTTP {code}: {b.decode('utf-8', 'replace')}", True)
    lines = b.decode("utf-8", "replace").splitlines()
    n = int(a.get("lines", 60))
    return txt("\n".join(lines[-n:]) or "(log empty)")


def t_go_home(a):
    return simple("POST", "/home")


KEYS_DOC = (
    "Key letters: 0-9 digits, * #, o=OK, u/d/l/r=arrows, [=left soft key, "
    "]=right soft key, g=green/call, e=red/end (home). A capital letter is a "
    "long press (e.g. ']' deletes one character, 'O' long OK). '_' waits 1 s. "
    "Text is typed multi-tap: 'hi' = 44_444 (pause between letters on the same key)."
)

TOOLS = [
    ("phone_info", "Facts about the phone: screen size, app cell grid, apps folder, wasm ABI. Needs no token.", {}, [], t_phone_info),
    ("list_apps", "List the wasm apps installed on the phone (bundled and on the SD card) with sizes.", {}, [], t_list_apps),
    (
        "push_app",
        "Upload a local .wasm app (weaver-sdk, wasm32-unknown-unknown) to the phone's SD card. "
        "The phone checks that it compiles. With run=true (default) it opens it at once.",
        {
            "path": {"type": "string", "description": "local path of the .wasm file"},
            "name": {"type": "string", "description": "file name on the phone (default: the local file name)"},
            "run": {"type": "boolean", "description": "open it now (default true)"},
        },
        ["path"],
        t_push_app,
    ),
    ("run_app", "Open an installed app by its file name (without .wasm).", {"name": {"type": "string"}}, ["name"], t_run_app),
    ("delete_app", "Remove an app from the phone's SD card.", {"name": {"type": "string"}}, ["name"], t_delete_app),
    (
        "press_keys",
        "Press keys on the phone keypad. " + KEYS_DOC,
        {
            "keys": {"type": "string", "description": "key letters"},
            "screenshot": {"type": "boolean", "description": "return a screenshot afterwards"},
            "half": {"type": "boolean", "description": "half-size screenshot (120x160)"},
        },
        ["keys"],
        t_press_keys,
    ),
    (
        "screenshot",
        "Take a PNG screenshot of the phone screen (240x320 logical canvas; half=true gives 120x160).",
        {"half": {"type": "boolean"}},
        [],
        t_screenshot,
    ),
    ("read_log", "Read the end of wtui's log (wasm app errors land here).", {"lines": {"type": "integer", "description": "last N lines (default 60)"}}, [], t_read_log),
    ("go_home", "Go back to the phone's home screen.", {}, [], t_go_home),
]
BY_NAME = {t[0]: t for t in TOOLS}


def tool_list():
    return [
        {"name": n, "description": d, "inputSchema": {"type": "object", "properties": p, "required": r}}
        for n, d, p, r, _ in TOOLS
    ]


def handle(msg):
    m = msg.get("method")
    p = msg.get("params") or {}
    if m == "initialize":
        return {
            "protocolVersion": p.get("protocolVersion", PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "devlink", "version": "1.0"},
            "instructions": "Drive a WeaverOS phone over devlink: push wasm apps, press keys, take screenshots. " + KEYS_DOC,
        }
    if m == "ping":
        return {}
    if m == "tools/list":
        return {"tools": tool_list()}
    if m == "tools/call":
        t = BY_NAME.get(p.get("name"))
        if not t:
            raise KeyError(f"unknown tool {p.get('name')}")
        try:
            return t[4](p.get("arguments") or {})
        except Exception as e:  # network down, bad path, bad name: a tool error, not a protocol error
            return txt(f"{type(e).__name__}: {e} (DEVLINK_URL={URL})", True)
    raise LookupError(m)


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if "id" not in msg:
            continue  # notifications (initialized, cancelled)
        try:
            out = {"jsonrpc": "2.0", "id": msg["id"], "result": handle(msg)}
        except LookupError as e:
            out = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"method not found: {e}"}}
        except Exception as e:
            out = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32603, "message": str(e)}}
        sys.stdout.write(json.dumps(out) + "\n")
        sys.stdout.flush()


if __name__ == "__main__":
    main()
