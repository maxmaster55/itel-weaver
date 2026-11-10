"""The app builder: a spoken or typed request becomes a WeaverOS app.

Claude gets the Weave spec (weave_spec.md) and the request, and replies
with one app. weave.check() compiles it and test-runs it the way the phone
would; any problem goes back to Claude to fix, a few times at most. Only an
app that passes is offered for download.

`build()` takes the AI as a function, so tests can use a fake one.
"""

import json
import os
import re
import subprocess
import sys

import weave

HERE = os.path.dirname(os.path.abspath(__file__))
MAX_TRIES = 4

with open(os.path.join(HERE, "weave_spec.md"), encoding="utf-8") as _f:
    SPEC = _f.read()

SYSTEM = (
    "You write apps for WeaverOS, a custom OS on a small keypad phone, in the Weave language "
    "described below. The user describes the app by voice, so the request may contain "
    "dictation slips: read it generously and build what they most likely mean. Make the app "
    "genuinely useful and good-looking within the phone's limits, with clear key hints. "
    "Use only what the spec lists. Reply with the complete app in one ```weave code block "
    "and nothing else; start it with a `// name: ...` line (a short name, at most 16 "
    "characters) and a one-line `//` comment saying how to use it.\n\n" + SPEC
)


def extract(reply):
    """The app source from Claude's reply: the first fenced block, or all of it."""
    m = re.search(r"```[a-zA-Z]*\s*\n(.*?)```", reply, re.S)
    code = m.group(1) if m else reply
    return code.strip() + "\n"


def slug(name):
    s = re.sub(r"[^a-z0-9]+", "-", (name or "app").lower()).strip("-")
    return (s[:24].strip("-") or "app")


def fallback_name(request):
    words = re.findall(r"[A-Za-z0-9]+", request)[:3]
    return " ".join(words).capitalize() or "My app"


CHECK_MEMORY = 300 * 1024 * 1024
CHECK_TIMEOUT = 30


def _limit_memory():
    try:
        import resource
        resource.setrlimit(resource.RLIMIT_AS, (CHECK_MEMORY, CHECK_MEMORY))
    except (ImportError, ValueError, OSError):
        pass


def check_isolated(code):
    """weave.check() in a child process with a memory cap and a timeout, so
    an app built to hang or eat memory cannot take the hub down."""
    try:
        r = subprocess.run([sys.executable, "-I", os.path.join(HERE, "weave.py"), "--json"],
                           input=code.encode("utf-8"), capture_output=True, timeout=CHECK_TIMEOUT,
                           preexec_fn=_limit_memory if os.name == "posix" else None)
    except subprocess.TimeoutExpired:
        return "the app is too slow to check", {"name": weave.header(code, "name")}
    try:
        out = json.loads(r.stdout.decode("utf-8", "replace").strip().splitlines()[-1])
        return out["problem"], out["info"]
    except (ValueError, IndexError, KeyError):
        why = "it used too much memory" if r.returncode != 0 else "no result"
        return f"the checker could not run the app ({why})", {"name": weave.header(code, "name")}


def build(request, ai, previous=None, max_tries=MAX_TRIES, log=None, check=check_isolated):
    """Make an app. `ai(system, messages)` returns Claude's reply text.

    With `previous` (an app's source) the request is a change to that app.
    Returns {"ok", "code", "name", "problem", "tries"}."""
    request = request.strip()
    if previous:
        first = ("Here is an existing WeaverOS app:\n\n```weave\n" + previous.strip() + "\n```\n\n"
                 "Change it as follows (spoken request): " + request +
                 "\n\nReply with the whole updated app.")
    else:
        first = "Build this WeaverOS app (spoken request): " + request
    messages = [{"role": "user", "content": first}]
    code, problem = "", "no reply"
    for attempt in range(1, max_tries + 1):
        reply = ai(SYSTEM, messages)
        code = extract(reply)
        if weave.header(code, "name") is None:
            code = f"// name: {fallback_name(request)}\n" + code
        problem, info = check(code)
        if log:
            log(f"attempt {attempt}: {problem or 'ok'}")
        if problem is None:
            return {"ok": True, "code": code, "name": info["name"], "problem": None, "tries": attempt}
        messages += [
            {"role": "assistant", "content": reply},
            {"role": "user", "content": (
                "The phone's checker compiled and test-ran that app and found this problem:\n"
                f"{problem}\n\nFix it (and anything similar) and reply with the whole app again.")},
        ]
    return {"ok": False, "code": code, "name": weave.header(code, "name"), "problem": problem,
            "tries": max_tries}
