#!/usr/bin/env python3
"""devlink-mcp: an MCP server (stdio, Python stdlib only) that drives a
WeaverOS phone through wtui's devlink HTTP server (port 4760).

Env:
  DEVLINK_URL    phone address, e.g. http://192.168.7.2:4760 (USB link) or
                 http://<tailnet-ip>:4760 (default http://192.168.7.2:4760)
  DEVLINK_TOKEN  the token from <data>/devlink.token on the phone
                 (Settings > Developer), or DEVLINK_TOKEN_FILE = a file holding it

Tools: apps and screen (phone_info, list_apps, push_app, run_app,
delete_app, press_keys, screenshot, read_log, go_home) and the phone's
services (device, battery, network, calls, SMS, contacts, call log,
notifications, audio, torch/lights/vibration, clock/alarm/timer, files on
the card, app logs, settings, an opt-in Linux shell, and `run` for the
command-line tools on the card). The list of
features and their names on every surface (app import, SDK, PROMPT.md, this
server) is os/tools/capabilities.json. See docs/57-phone-agent.md.

What changes something is logged on the phone (<data>/devlink.log). The
owner limits agents in Settings > Developer: calls & SMS, writing files
(both on by default), the Linux shell and run tools (off by default).
"""

import base64
import json
import os
import re
import sys
import urllib.error
import urllib.parse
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


# ---------------------------------------------------------------- phone services
# JSON in and out (os/linux/tui/src/devsvc.rs on the phone).


def jcall(method, path, args=None, timeout=30, query=None):
    """Call a devsvc route with a JSON body; the answer as pretty JSON text."""
    if query:
        q = {k: v for k, v in query.items() if v is not None}
        if q:
            path += "?" + urllib.parse.urlencode(q)
    body = None
    if args is not None:
        body = json.dumps({k: v for k, v in args.items() if v is not None}).encode()
    code, _, b = call(method, path, body, timeout)
    s = b.decode("utf-8", "replace").strip()
    try:
        s = json.dumps(json.loads(s), indent=1, ensure_ascii=False)
    except ValueError:
        pass
    return txt(s if code == 200 else f"HTTP {code}: {s}", code != 200)


def pick(a, *keys):
    return {k: a.get(k) for k in keys}


def t_device_info(a):
    return jcall("GET", "/device")


def t_battery(a):
    return jcall("GET", "/battery")


def t_headset(a):
    return jcall("GET", "/headset")


def t_network(a):
    return jcall("GET", "/net")


def t_set_mobile_data(a):
    return jcall("POST", "/net/data", {"on": bool(a["on"])})


def t_call_state(a):
    return jcall("GET", "/call")


def t_call_dial(a):
    return jcall("POST", "/call/dial", {"number": a["number"]})


def t_call_answer(a):
    return jcall("POST", "/call/answer", {})


def t_call_hangup(a):
    return jcall("POST", "/call/hangup", {})


def t_call_control(a):
    """In-call controls: one action per call (crate::incall on the phone)."""
    act = a["action"]
    if act in ("speaker", "mute"):
        return jcall("POST", "/call/" + act, {"on": bool(a.get("on", True))})
    if act == "volume":
        return jcall("POST", "/call/volume", pick(a, "value", "step"))
    if act in ("hold", "merge"):
        return jcall("POST", "/call/" + act, {})
    if act == "end":
        return jcall("POST", "/call/end", pick(a, "idx", "which"))
    if act == "reject":
        return jcall("POST", "/call/reject", {"reply": a.get("reply", 0)})
    return txt("action: speaker, mute, volume, hold, merge, end, reject", True)


def t_sms_list(a):
    return jcall("GET", "/sms", query=pick(a, "limit", "number"), timeout=40)


def t_sms_read(a):
    return jcall("GET", "/sms/read", query={"i": a["i"]}, timeout=40)


def t_sms_send(a):
    return jcall("POST", "/sms/send", {"to": a["to"], "text": a["text"]}, timeout=120)


def t_contacts_list(a):
    return jcall("GET", "/contacts", query=pick(a, "q"))


def t_contact_add(a):
    return jcall("POST", "/contacts", pick(a, "name", "number"))


def t_call_log(a):
    return jcall("GET", "/calllog", query=pick(a, "limit"))


def t_notifications_list(a):
    return jcall("GET", "/notifications", query=pick(a, "limit"))


def t_notification_post(a):
    return jcall("POST", "/notifications", pick(a, "title", "body"))


def t_audio_status(a):
    return jcall("GET", "/audio")


def t_audio_play(a):
    return jcall("POST", "/audio/play", pick(a, "path"))


def t_audio_stop(a):
    return jcall("POST", "/audio/stop", {})


def t_audio_tone(a):
    return jcall("POST", "/audio/tone", pick(a, "hz", "ms"))


def t_audio_volume(a):
    return jcall("POST", "/audio/volume", pick(a, "level"))


def t_torch(a):
    return jcall("POST", "/torch", {"on": bool(a.get("on", True))})


def t_lights(a):
    return jcall("POST", "/lights", pick(a, "screen", "keypad"))


def t_vibrate(a):
    return jcall("POST", "/vibrate", pick(a, "ms"))


def t_clock_get(a):
    return jcall("GET", "/clock")


def t_clock_set(a):
    return jcall("POST", "/clock", pick(a, "tz_min", "auto_time", "clock24", "unix"))


def t_alarm_set(a):
    return jcall("POST", "/alarm", pick(a, "hour", "minute", "on"))


def t_timer_start(a):
    return jcall("POST", "/timer", pick(a, "secs"))


def t_files_list(a):
    return jcall("GET", "/files", query={"path": a.get("path") or "/sdcard"})


def t_file_read(a):
    return jcall("GET", "/files/read", query=pick(a, "path", "offset", "max"))


def t_file_write(a):
    if a.get("local_path"):
        with open(os.path.expanduser(a["local_path"]), "rb") as f:
            data = f.read()
    else:
        data = (a.get("text") or "").encode()
    q = urllib.parse.urlencode({"path": a["path"], "append": "1" if a.get("append") else "0"})
    code, _, b = call("PUT", f"/files?{q}", data, 120)
    s = b.decode("utf-8", "replace").strip()
    return txt(s if code == 200 else f"HTTP {code}: {s}", code != 200)


def t_app_log(a):
    q = urllib.parse.urlencode({"app": a.get("app", ""), "lines": int(a.get("lines", 100))})
    code, _, b = call("GET", f"/log?{q}")
    s = b.decode("utf-8", "replace").strip()
    return txt((s or "(no lines)") if code == 200 else f"HTTP {code}: {s}", code != 200)


def t_settings_get(a):
    return jcall("GET", "/settings", query=pick(a, "key"))


def t_settings_set(a):
    return jcall("POST", "/settings", {"key": a["key"], "value": a["value"]})


def t_shell(a):
    t = int(a.get("timeout", 20))
    return jcall("POST", "/shell", {"cmd": a["cmd"], "timeout": t}, timeout=t + 15)


def t_agent_chats(a):
    return jcall("GET", "/agent")


def t_agent_ask(a):
    return jcall("POST", "/agent/ask", {"text": a["text"]})


def t_agent_retry(a):
    return jcall("POST", "/agent/retry", {"id": a["id"]})


def t_agent_delete(a):
    if a.get("all"):
        return jcall("POST", "/agent/delete", {"all": True})
    if not a.get("id"):
        return txt("id (from agent_chats) or all=true", True)
    return jcall("POST", "/agent/delete", {"id": a["id"]})


def t_run(a):
    t = int(a.get("timeout", 20))
    body = {"argv": a["argv"]} if a.get("argv") else {"cmd": a["cmd"]}
    return jcall("POST", "/run", {**body, "timeout": t}, timeout=t + 15)


def t_run_list(a):
    return jcall("GET", "/run/list")


KEYS_DOC = (
    "Key letters: 0-9 digits, * #, o=OK, u/d/l/r=arrows, [=left soft key, "
    "]=right soft key, g=green/call, e=red/end (home). A capital letter is a "
    "long press (e.g. ']' deletes one character, 'O' long OK). '_' waits 1 s. "
    "Text is typed multi-tap: 'hi' = 44_444 (pause between letters on the same key)."
)

S, I, B = {"type": "string"}, {"type": "integer"}, {"type": "boolean"}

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
    ("run_app", "Open an installed app by its file name (without .wasm).", {"name": S}, ["name"], t_run_app),
    ("delete_app", "Remove an app from the phone's SD card.", {"name": S}, ["name"], t_delete_app),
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
        {"half": B},
        [],
        t_screenshot,
    ),
    ("read_log", "Read the end of wtui's log (wasm app errors land here).", {"lines": {"type": "integer", "description": "last N lines (default 60)"}}, [], t_read_log),
    ("go_home", "Go back to the phone's home screen.", {}, [], t_go_home),
    # ---- phone services (JSON answers)
    ("device_info", "Phone facts: model, wtui version, kernel, uptime, memory, card space, network interfaces, battery, network, the owner's agent scopes.", {}, [], t_device_info),
    ("battery", "Battery: percent, status, charging, voltage, current, temperature, charger online.", {}, [], t_battery),
    ("headset", "Headset jack: plugged in, button down, button presses since boot, sound routed to the headset. Read only.", {}, [], t_headset),
    ("network", "Cellular state: registered, operator, radio (GSM/EDGE/LTE), signal (csq, %, dBm), SIM, GPRS attach, APN.", {}, [], t_network),
    ("set_mobile_data", "Turn mobile data on or off (saved in Settings > Network).", {"on": B}, ["on"], t_set_mobile_data),
    ("call_state", "Calls in progress: state (idle, dialling, ringing out, active, incoming, held) and numbers.", {}, [], t_call_state),
    (
        "call_dial",
        "DANGEROUS, costs money: place a real phone call. Opens the phone's own call screen (the owner sees it and can end it). "
        "Only when the user explicitly asked for this call. Max 3 per 10 min; needs Settings > Developer > Agent: calls & SMS.",
        {"number": {"type": "string", "description": "international format, e.g. +20..."}},
        ["number"],
        t_call_dial,
    ),
    ("call_answer", "Answer the ringing call (needs the calls & SMS scope).", {}, [], t_call_answer),
    ("call_hangup", "End the call in progress or reject the ringing one (needs the calls & SMS scope).", {}, [], t_call_hangup),
    (
        "call_control",
        "Control the call in progress (needs the calls & SMS scope): action=speaker|mute with on=true/false; "
        "volume with value=0..7 or step=+1/-1 (kept for later calls; works without a call); hold (hold, resume, "
        "swap between two calls, take a waiting call); merge (conference); end with which=active (default: end it, "
        "the held/waiting one comes back) or which=held (end held / turn a waiting call away) or idx=N; reject a "
        "ringing call with quick reply=0..3 sent as an SMS. call_state shows speaker, muted, volume and contact names.",
        {
            "action": {"type": "string", "enum": ["speaker", "mute", "volume", "hold", "merge", "end", "reject"]},
            "on": {"type": "boolean"},
            "value": I,
            "step": I,
            "which": {"type": "string", "enum": ["active", "held"]},
            "idx": I,
            "reply": I,
        },
        ["action"],
        t_call_control,
    ),
    (
        "sms_list",
        "List text messages, newest first (text cut at 160 chars; sms_read gives one in full). Asks the modem: a few seconds.",
        {"limit": {"type": "integer", "description": "default 20"}, "number": {"type": "string", "description": "only this number"}},
        [],
        t_sms_list,
    ),
    ("sms_read", "Read one message in full by its place `i` in sms_list.", {"i": I}, ["i"], t_sms_read),
    (
        "sms_send",
        "DANGEROUS, costs money: send a real SMS and wait for the network's answer (up to 90 s). Only when the user explicitly asked. "
        "Max 640 chars, 5 per hour; needs the calls & SMS scope.",
        {"to": S, "text": S},
        ["to", "text"],
        t_sms_send,
    ),
    ("contacts_list", "List contacts (phone and SIM), optionally filtered by name or number.", {"q": S}, [], t_contacts_list),
    ("contact_add", "Add a contact to the phone.", {"name": S, "number": S}, ["name", "number"], t_contact_add),
    ("call_log", "Recent calls: in / out / missed, number, contact name, time (unix), seconds.", {"limit": I}, [], t_call_log),
    ("notifications_list", "The phone's notification list (missed calls, messages, app notices) and the unread count.", {"limit": I}, [], t_notifications_list),
    ("notification_post", "Post a notification on the phone (banner + list).", {"title": S, "body": S}, ["title"], t_notification_post),
    ("audio_status", "Music player state: playing, title, artist, position, length, volume.", {}, [], t_audio_status),
    ("audio_play", "Play an audio file from the card (mp3, wav, ogg), e.g. /sdcard/Music/x.mp3 (files_list finds them).", {"path": S}, ["path"], t_audio_play),
    ("audio_stop", "Stop the music.", {}, [], t_audio_stop),
    ("audio_tone", "Play a tone on the speaker.", {"hz": {"type": "integer", "description": "20..10000, default 880"}, "ms": {"type": "integer", "description": "1..5000, default 300"}}, [], t_audio_tone),
    ("audio_volume", "Set the music volume.", {"level": {"type": "integer", "description": "0..10"}}, ["level"], t_audio_volume),
    ("torch", "Torch LED on or off.", {"on": B}, ["on"], t_torch),
    ("lights", "Screen backlight (0..100 %, never fully dark) and/or keypad light, until the screen sleeps.", {"screen": I, "keypad": B}, [], t_lights),
    ("vibrate", "Vibrate the phone.", {"ms": {"type": "integer", "description": "0..5000, default 400"}}, [], t_vibrate),
    ("clock_get", "Time, time zone, 12/24 h, the alarm and the timer.", {}, [], t_clock_get),
    (
        "clock_set",
        "Set the time zone (minutes east of UTC, e.g. 120 for Egypt), automatic time, the 24 h clock, or the time itself (unix; only with auto_time false).",
        {"tz_min": I, "auto_time": B, "clock24": B, "unix": I},
        [],
        t_clock_set,
    ),
    ("alarm_set", "Set the Clock alarm (hour, minute) or turn it off (on=false).", {"hour": I, "minute": I, "on": B}, [], t_alarm_set),
    ("timer_start", "Start the Clock timer for `secs` seconds (0 stops it).", {"secs": I}, ["secs"], t_timer_start),
    ("files_list", "List a folder on the SD card (default /sdcard).", {"path": S}, [], t_files_list),
    (
        "file_read",
        "Read a file on the SD card: text, or base64 for binary. Max 1 MB per call; use offset for more.",
        {"path": S, "offset": I, "max": {"type": "integer", "description": "bytes, default 65536"}},
        ["path"],
        t_file_read,
    ),
    (
        "file_write",
        "Write a file on the SD card (not under /sdcard/.weaveros) from `text` or a local file `local_path`. Max 4 MB; needs the files scope.",
        {"path": S, "text": S, "local_path": S, "append": B},
        ["path"],
        t_file_write,
    ),
    ("app_log", "wtui's log lines that mention an app (wasm app errors, devlink), the last N.", {"app": S, "lines": I}, [], t_app_log),
    ("settings_get", "All settings (or one `key`), plus the look: theme, accent and their choices.", {"key": S}, [], t_settings_get),
    (
        "settings_set",
        "Change one setting, e.g. brightness 60, silent true, ring_vol 5, timeout_s 60, theme 'navy', accent 'mint'. "
        "The agent scopes and the lock PIN are read-only.",
        {"key": S, "value": {"description": "string, number or boolean"}},
        ["key", "value"],
        t_settings_set,
    ),
    (
        "shell",
        "Run a command in the phone's Linux shell (busybox sh, as root) and return exit code, stdout and stderr (64 KB max each). "
        "Works only when the owner turned on Settings > Developer > Agent: Linux shell (off by default); the status bar shows $ and "
        "every command is logged on the phone. Never write BOOT0/BOOT1/KernelImg/NV; never read raw 0x40600000.., 0xE0.., 0xD15E.. "
        "(it freezes the phone).",
        {"cmd": S, "timeout": {"type": "integer", "description": "seconds, 1..120, default 20"}},
        ["cmd"],
        t_shell,
    ),
    (
        "agent_chats",
        "The phone's Agent chats (requests for apps sent to the cloud agent as GitHub issues): state (sending, waiting, building, "
        "done, failed, declined), the phone's reason in words (why) and the raw network/GitHub error (raw), the agent's answer, "
        "the installed app, the issue link, and whether a delete closes that issue.",
        {},
        [],
        t_agent_chats,
    ),
    (
        "agent_ask",
        "Ask the cloud agent for an app from the phone, as the owner would on the Agent screen (opens a GitHub issue labelled "
        "phone-agent; the phone keeps it until GitHub confirms, retrying while data is down). Only when the user asked for it.",
        {"text": S},
        ["text"],
        t_agent_ask,
    ),
    (
        "agent_retry",
        "Retry an Agent chat: send a failed request again (same id, so no second issue), try a waiting send now, or fetch an app "
        "that did not install.",
        {"id": S},
        ["id"],
        t_agent_retry,
    ),
    (
        "agent_delete",
        "Delete one Agent chat (id) or all of them (all=true) from the phone; the GitHub issue each one opened is closed too.",
        {"id": S, "all": B},
        [],
        t_agent_delete,
    ),
    (
        "run",
        "Run ONE allowed tool on the phone (no shell: no pipes, redirects or globbing) and return exit code, stdout, stderr "
        "(64 KB max each). Tools: jq, sqlite3, curl (TLS), socat, rsync, strace, file, bc, sox, lame, zip, unzip, xz, plus busybox "
        "applets (ls cat grep sed sort find cp tar df free ps ...); run_list shows what is installed. Never reachable: /dev/mtd*, "
        "flash, mocord, phoned, reboot/poweroff, interpreters (sh, awk, lua). Works only when the owner turned on Settings > "
        "Developer > Agent: run tools (off by default). Example: cmd \"sox rec.wav rec.mp3\" (cwd is /sdcard).",
        {"cmd": S, "argv": {"type": "array", "items": S, "description": "alternative to cmd: program and arguments"}, "timeout": {"type": "integer", "description": "seconds, 1..120, default 20"}},
        [],
        t_run,
    ),
    (
        "run_list",
        "List the tools `run` may start, which of them are installed on the card, and whether the owner enabled it.",
        {},
        [],
        t_run_list,
    ),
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
            "serverInfo": {"name": "devlink", "version": "2.0"},
            "instructions": "Drive a WeaverOS phone over devlink: push wasm apps, press keys, take screenshots, and use the "
            "phone's services (calls, SMS, contacts, notifications, audio, lights, clock, files, settings, shell, run). Calls and "
            "SMS cost the owner money: only when asked. " + KEYS_DOC,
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
