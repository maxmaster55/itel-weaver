"""itel hub: AI chat, web launcher, tools and news for feature phones.

Built for the itel IT9220's stock browser (and CloudMosa Cloud Phone): plain
HTML forms, no JavaScript, no cookies, pages of a few kilobytes. The stock
OS menu shortcut can be pointed here (see README.md and docs/history.md).

Environment variables:
  APP_PASSWORD       password to open the hub (required)
  PROVIDER           "anthropic" (default) or "openai"
  ANTHROPIC_API_KEY  your Claude API key (when PROVIDER=anthropic)
  ANTHROPIC_MODEL    default: claude-opus-5-5
  OPENAI_API_KEY     your OpenAI key (when PROVIDER=openai)
  OPENAI_MODEL       default: gpt-5
  DATA_DIR           where notes, to-dos, bookmarks and feeds are saved
                     (default: ./data)
  FEATURE_REPO       owner/name of the GitHub repo where "Request a feature"
                     opens issues (needs GITHUB_TOKEN with Issues: read and write)
  GIST_ID, GITHUB_TOKEN
                     optional: also keep that data in a private GitHub gist,
                     so it survives free hosts that wipe their disk on sleep
  BUILD_MODEL        model for the WeaverOS app builder (default: ANTHROPIC_MODEL)
  STT_API_KEY        key for speech-to-text (voice typing from the phone);
                     falls back to OPENAI_API_KEY. Without one, /api/dictate
                     says that speech-to-text is not set up.
  STT_BASE_URL       optional: another OpenAI-compatible transcription service
  STT_MODEL          default: whisper-1
  PORT               default: 8000
  MAX_TURNS          past exchanges sent to the AI, default: 20
"""

import hashlib
import hmac
import subprocess
import tempfile
import html
import json
import os
import re
import threading
import time
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import builder
import tools
import web
import ytube

PASSWORD = os.environ.get("APP_PASSWORD", "")
PROVIDER = os.environ.get("PROVIDER", "anthropic").strip().lower()
ANTHROPIC_MODEL = os.environ.get("ANTHROPIC_MODEL", "claude-opus-5-5")
OPENAI_MODEL = os.environ.get("OPENAI_MODEL", "gpt-5")
MAX_TURNS = max(1, int(os.environ.get("MAX_TURNS", "20")))
DATA_DIR = os.environ.get("DATA_DIR", os.path.join(os.path.dirname(os.path.abspath(__file__)), "data"))

SYSTEM_PROMPT = (
    "You are a helpful assistant. The user is reading on a small feature-phone "
    "screen with a very basic browser. Keep answers short and direct unless the "
    "user asks for detail. Use plain text only: no markdown, no tables, no "
    "headings, no bold. Use short paragraphs and simple '-' lists if needed. "
    "Reply in the same language the user writes in."
)

LOCK = threading.Lock()


def token():
    """The access key in every link. It comes from the password, so links and
    bookmarks keep working after the server restarts, and change if the
    password changes."""
    return hmac.new(PASSWORD.encode(), b"itel-hub-v1", hashlib.sha256).hexdigest()[:20]


# ---------------------------------------------------------------- storage

STATE = {"chat": [], "notes": [], "todos": [], "bookmarks": [], "feeds": None,
         "city": "", "requests": [], "apps": [], "next_id": 1}
WEB_CACHE = {}        # url -> (time, simplified doc); small LRU


GIST_ID = os.environ.get("GIST_ID", "").strip()
GITHUB_TOKEN = os.environ.get("GITHUB_TOKEN", "").strip()
FEATURE_REPO = os.environ.get("FEATURE_REPO", "").strip()
_gist_dirty = threading.Event()
_gist_ok = threading.Event()      # set once the gist was read (or found empty)


def _gist(method, body=None):
    import urllib.request
    req = urllib.request.Request(
        f"https://api.github.com/gists/{GIST_ID}", method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Authorization": f"Bearer {GITHUB_TOKEN}",
                 "Accept": "application/vnd.github+json", "User-Agent": "itel-hub"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.loads(r.read())


def _gist_read():
    """Return the saved dict, {} for an empty gist, or raise."""
    f = _gist("GET")["files"].get("hub.json")
    text = (f or {}).get("content", "").strip()
    data = json.loads(text) if text else {}
    return data if isinstance(data, dict) else {}


def _gist_writer():
    delay = 5
    while True:
        _gist_dirty.wait()
        time.sleep(delay)      # batch quick edits into one upload
        if not _gist_ok.is_set():
            # never overwrite the gist before we've managed to read it once
            try:
                data = _gist_read()
            except Exception as e:
                print("still can't read gist:", type(e).__name__, e)
                delay = min(delay * 2, 300)
                continue
            with LOCK:
                merge(data, keep_newer=True)
            _gist_ok.set()
        _gist_dirty.clear()
        with LOCK:
            text = json.dumps(STATE, ensure_ascii=False)
        try:
            _gist("PATCH", {"files": {"hub.json": {"content": text}}})
            delay = 5
        except Exception as e:
            print("could not save to gist:", type(e).__name__, e)
            _gist_dirty.set()   # try again later
            delay = min(delay * 2, 300)


def merge(data, keep_newer=False):
    """Load saved data into STATE. With keep_newer, items made since start-up
    (before the gist could be read) are kept too."""
    for k, v in data.items():
        if k not in STATE:
            continue
        if keep_newer and isinstance(v, list) and isinstance(STATE[k], list) and k != "chat":
            have = {json.dumps(x, sort_keys=True) for x in v}
            STATE[k] = v + [x for x in STATE[k] if json.dumps(x, sort_keys=True) not in have]
        elif not keep_newer or not STATE[k]:
            STATE[k] = v
    STATE["next_id"] = max([STATE["next_id"]] + [
        x.get("id", 0) + 1 for k in ("notes", "todos", "bookmarks", "requests", "apps") for x in STATE[k]
        if isinstance(x, dict)])


def load():
    data = None
    if GIST_ID and GITHUB_TOKEN:
        try:
            data = _gist_read()
            _gist_ok.set()
        except Exception as e:
            print("could not read gist (will retry before saving):", type(e).__name__, e)
        threading.Thread(target=_gist_writer, daemon=True).start()
    if data is None:
        try:
            with open(os.path.join(DATA_DIR, "hub.json"), encoding="utf-8") as f:
                data = json.load(f)
        except FileNotFoundError:
            pass
        except Exception as e:
            print("could not read hub.json:", e)
    if isinstance(data, dict):
        merge(data)
    if STATE["feeds"] is None:
        STATE["feeds"] = [list(x) for x in tools.DEFAULT_FEEDS]
    for a in STATE["apps"]:
        if a.get("status") == "building":   # the server restarted mid-build
            a.update(status="failed", problem="The server restarted while building. Try again.")


def save():
    """Write the state atomically (and queue a gist upload). Call with LOCK held."""
    try:
        os.makedirs(DATA_DIR, exist_ok=True)
        path = os.path.join(DATA_DIR, "hub.json")
        tmp = path + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(STATE, f, ensure_ascii=False)
        os.replace(tmp, path)
    except OSError as e:
        print("could not save hub.json:", e)
    if GIST_ID and GITHUB_TOKEN:
        _gist_dirty.set()


def new_id():
    i = STATE["next_id"]
    STATE["next_id"] = i + 1
    return i


# ---------------------------------------------------------------- AI

_anthropic_client = None
_openai_client = None


def ask_ai(messages):
    global _anthropic_client, _openai_client
    if PROVIDER == "openai":
        if _openai_client is None:
            from openai import OpenAI
            _openai_client = OpenAI()
        resp = _openai_client.chat.completions.create(
            model=OPENAI_MODEL,
            messages=[{"role": "system", "content": SYSTEM_PROMPT}] + messages,
        )
        return resp.choices[0].message.content or "(empty reply)"

    if _anthropic_client is None:
        import anthropic
        _anthropic_client = anthropic.Anthropic()
    resp = _anthropic_client.beta.messages.create(
        model=ANTHROPIC_MODEL,
        max_tokens=16000,
        system=SYSTEM_PROMPT,
        messages=messages,
        output_config={"effort": "low"},
        betas=["server-side-fallback-2026-07-01"],
        fallbacks="default",
    )
    if resp.stop_reason == "refusal":
        return "(Claude declined to answer that one.)"
    text = "".join(b.text for b in resp.content if b.type == "text").strip()
    if resp.stop_reason == "max_tokens":
        text += "\n(reply cut off)"
    return text or "(empty reply)"


BUILD_MODEL = os.environ.get("BUILD_MODEL", "").strip() or ANTHROPIC_MODEL

STT_MODEL = os.environ.get("STT_MODEL", "whisper-1").strip()
STT_MAX_BYTES = 200_000   # the phone sends at most 64 KB of AMR


def stt_key():
    return (os.environ.get("STT_API_KEY") or os.environ.get("OPENAI_API_KEY") or "").strip()


def to_wav(audio):
    """The phone's recording (AMR, or WAV) as 16 kHz mono WAV bytes."""
    ff = ytube.ffmpeg()
    if not ff:
        raise RuntimeError("ffmpeg is missing on the server.")
    with tempfile.TemporaryDirectory() as d:
        src, dst = os.path.join(d, "in.bin"), os.path.join(d, "out.wav")
        with open(src, "wb") as f:
            f.write(audio)
        r = subprocess.run([ff, "-loglevel", "error", "-y", "-i", src, "-ar", "16000", "-ac", "1", dst],
                           capture_output=True, timeout=60)
        if r.returncode != 0 or not os.path.exists(dst):
            raise RuntimeError("The recording could not be read.")
        with open(dst, "rb") as f:
            return f.read()


def transcribe(audio):
    """(text, problem). The words in a recording from the phone's microphone."""
    key = stt_key()
    if not key:
        return "", "Speech-to-text is not set up on the hub. It needs STT_API_KEY or OPENAI_API_KEY."
    try:
        wav = to_wav(audio)
        from openai import OpenAI
        client = OpenAI(api_key=key, base_url=os.environ.get("STT_BASE_URL") or None)
        resp = client.audio.transcriptions.create(model=STT_MODEL, file=("speech.wav", wav, "audio/wav"))
        return (getattr(resp, "text", "") or "").strip(), ""
    except Exception as e:
        print("dictate error", type(e).__name__, e)
        return "", f"The hub could not turn the recording into words ({type(e).__name__})."


def ask_builder(system, messages):
    """One turn of the app builder (more effort than chat: it writes code)."""
    global _anthropic_client, _openai_client
    if PROVIDER == "openai":
        if _openai_client is None:
            from openai import OpenAI
            _openai_client = OpenAI()
        resp = _openai_client.chat.completions.create(
            model=OPENAI_MODEL, messages=[{"role": "system", "content": system}] + messages)
        return resp.choices[0].message.content or ""
    if _anthropic_client is None:
        import anthropic
        _anthropic_client = anthropic.Anthropic()
    resp = _anthropic_client.beta.messages.create(
        model=BUILD_MODEL,
        max_tokens=16000,
        system=system,
        messages=messages,
        output_config={"effort": "medium"},
        betas=["server-side-fallback-2026-07-01"],
        fallbacks="default",
    )
    if resp.stop_reason == "refusal":
        raise RuntimeError("Claude declined to build that app.")
    return "".join(b.text for b in resp.content if b.type == "text")


def plain(text):
    text = re.sub(r"\*\*(.+?)\*\*", r"\1", text)
    text = re.sub(r"^#{1,6}\s*", "", text, flags=re.M)
    text = re.sub(r"`{3}[a-zA-Z]*\n?", "", text)
    return text


# ---------------------------------------------------------------- HTML

E = html.escape


def q(**kw):
    """Query string with the access key."""
    kw = {"s": token(), **kw}
    return "?" + urllib.parse.urlencode(kw)


def page(title, body, home=True, refresh=None):
    nav = f'<a href="/{q()}" accesskey="0">0 Home</a><hr>' if home else ""
    meta = f'<meta http-equiv="refresh" content="{refresh}">' if refresh else ""
    return (
        '<html><head><meta http-equiv="Content-Type" content="text/html; charset=utf-8">'
        f'<meta name="viewport" content="width=device-width">{meta}'
        f"<title>{E(title)}</title></head>"
        '<body style="font-family:sans-serif;margin:4px;word-wrap:break-word">'
        f"{nav}{body}</body></html>"
    ).encode("utf-8", "replace")


def hidden():
    return f'<input type=hidden name=s value="{token()}">'


def err(msg):
    return f'<p style="color:red">{E(msg)}</p>' if msg else ""


def login_page(error=""):
    return page("Login", err(error) +
                "<form method=post action=/login>Password:<br>"
                "<input type=password name=p size=12><br>"
                "<input type=submit value=Enter></form>", home=False)


MENU = [("1", "/chat", "AI chat"), ("2", "/web", "Web"), ("3", "/notes", "Notes"),
        ("4", "/todo", "To-do"), ("5", "/calc", "Calculator"),
        ("6", "/conv", "Converter"), ("7", "/weather", "Weather"), ("8", "/news", "News"),
        ("9", "/yt", "YouTube")]


def home_page():
    items = "".join(f'<a href="{p}{q()}" accesskey="{k}">{k} {E(n)}</a><br>' for k, p, n in MENU)
    items += f'<a href="/req{q()}" accesskey="*">* Request a feature</a><br>'
    items += f'<a href="/build{q()}" accesskey="#"># Build a WeaverOS app</a><br>'
    tip = ("<p><small>Press the number keys to jump. Bookmark this page to skip "
           "the password next time.</small></p>")
    return page("itel hub", f"<b>itel hub</b><br>{items}{tip}", home=False)


# ---------------------------------------------------------------- chat

def chat_page(note=""):
    out = [f"<form method=post action=/chat/send>{hidden()}"
           '<textarea name=t rows=3 cols=20 style="width:98%"></textarea><br>'
           f'<input type=submit value=Send> <a href="/chat/new{q()}">New</a> '
           f'<a href="/chat{q()}">Reload</a></form>', err(note)]
    with LOCK:
        msgs = list(STATE["chat"][-2 * MAX_TURNS:])
    pairs = [msgs[i:i + 2] for i in range(0, len(msgs), 2)]
    for pair in reversed(pairs):
        for m in pair:
            who = "You" if m["role"] == "user" else "AI"
            out.append(f"<p><b>{who}:</b> {E(plain(m['content'])).replace(chr(10), '<br>')}</p>")
        out.append("<hr>")
    return page("Chat", "".join(out))


# ---------------------------------------------------------------- web

def web_home(note=""):
    with LOCK:
        bms = list(STATE["bookmarks"])
    out = [err(note),
           f"<form method=get action=/web/go>{hidden()}"
           "Address or search:<br><input name=u size=18 style=\"width:95%\"><br>"
           "<input type=submit value=Go></form><b>Bookmarks</b><br>"]
    for b in bms:
        out.append(f'<a href="/web/view{q(u=b["url"])}">{E(b["name"])}</a> '
                   f'<small><a href="/web/unmark{q(id=b["id"])}">[x]</a></small><br>')
    if not bms:
        out.append("<small>None yet. Open a page and press Bookmark.</small><br>")
    out.append("<p><small>Quick: "
               f'<a href="/web/view{q(u="https://lite.cnn.com/")}">CNN lite</a> '
               f'<a href="/web/view{q(u="https://en.m.wikipedia.org/")}">Wikipedia</a> '
               f'<a href="/web/view{q(u="https://ar.m.wikipedia.org/")}">ويكيبيديا</a>'
               "</small></p>")
    return page("Web", "".join(out))


def get_doc(url, refresh=False):
    with LOCK:
        hit = WEB_CACHE.pop(url, None)
        if hit and not refresh and time.time() - hit[0] < 900:
            WEB_CACHE[url] = hit          # most recently used goes last
            return hit[1]
    final, mime, text = web.fetch(url)
    doc = web.simplify(final, text, mime)
    doc["url"] = final
    with LOCK:
        WEB_CACHE[url] = (time.time(), doc)
        while len(WEB_CACHE) > 40:
            WEB_CACHE.pop(next(iter(WEB_CACHE)))
    return doc


def web_view(url, n, refresh=False):
    try:
        doc = get_doc(url, refresh)
    except web.FetchError as e:
        return web_home(f"{e} ({url[:80]})")
    pages = doc["pages"]
    n = max(0, min(n, len(pages) - 1))
    body = pages[n]

    def link(m):
        i = int(m.group(1))
        if not 1 <= i <= len(doc["links"]):
            return "<a>"
        return f'<a href="/web/view{q(u=doc["links"][i - 1])}">'

    body = re.sub(r"\x00L(\d+)\x00", link, body).replace("\x00E\x00", "</a>")

    def form(m):
        i = int(m.group(1))
        if i >= len(doc["forms"]):
            return ""
        f = doc["forms"][i]
        parts = [f"<form method=get action=/web/form>{hidden()}"
                 f'<input type=hidden name=_a value="{E(f["action"])}">']
        for kind, name, value in f["fields"]:
            if kind == "hidden":
                parts.append(f'<input type=hidden name="f_{E(name)}" value="{E(value)}">')
            else:
                parts.append(f'<input name="f_{E(name)}" value="{E(value)}" size=14> ')
        parts.append("<input type=submit value=Go></form>")
        return "".join(parts)

    body = re.sub(r"\x00F(\d+)\x00", form, body)
    nav = []
    if n > 0:
        nav.append(f'<a href="/web/view{q(u=url, n=n - 1)}" accesskey="7">7 Prev</a>')
    if n < len(pages) - 1:
        nav.append(f'<a href="/web/view{q(u=url, n=n + 1)}" accesskey="9">9 Next</a>')
    pos = f"{n + 1}/{len(pages)} " if len(pages) > 1 else ""
    navs = (" | ".join(nav) + "<br>") if nav else ""
    top = (f"<b>{E(doc['title'][:80])}</b><br><small>{pos}"
           f'<a href="/web{q()}" accesskey="1">1 Web</a> '
           f'<a href="/web/mark{q(u=url)}">Bookmark</a> '
           f'<a href="/web/view{q(u=url, n=n, r=1)}">Reload</a></small><br>{navs}')
    return page(doc["title"][:40], f"{top}<hr>{body}<hr>{navs}<small>{E(doc['url'][:100])}</small>")


# ---------------------------------------------------------------- notes / todo

def notes_page(note=""):
    with LOCK:
        items = list(reversed(STATE["notes"]))
    out = [err(note), f"<form method=post action=/notes/add>{hidden()}"
           '<textarea name=t rows=3 cols=20 style="width:98%"></textarea><br>'
           "<input type=submit value=Save></form>"]
    for n in items:
        when = time.strftime("%d %b %H:%M", time.gmtime(n["t"]))
        out.append(f"<p><small>{when} <a href=\"/notes/del{q(id=n['id'])}\">[delete]</a></small><br>"
                   f"{E(n['text']).replace(chr(10), '<br>')}</p>")
    if not items:
        out.append("<small>No notes yet.</small>")
    return page("Notes", "".join(out))


def todo_page(note=""):
    with LOCK:
        items = list(STATE["todos"])
    out = [err(note), f"<form method=post action=/todo/add>{hidden()}"
           "<input name=t size=16> <input type=submit value=Add></form>"]
    for t in items:
        box = "[x]" if t["done"] else "[ ]"
        text = f"<s>{E(t['text'])}</s>" if t["done"] else E(t["text"])
        out.append(f'<a href="/todo/toggle{q(id=t["id"])}">{box}</a> {text} '
                   f'<small><a href="/todo/del{q(id=t["id"])}">del</a></small><br>')
    if any(t["done"] for t in items):
        out.append(f'<p><a href="/todo/clear{q()}">Remove done items</a></p>')
    if not items:
        out.append("<small>Nothing to do.</small>")
    return page("To-do", "".join(out))


# ---------------------------------------------------------------- tools pages

def calc_page(expr="", res="", note=""):
    body = (f"<form method=get action=/calc>{hidden()}"
            f'<input name=e value="{E(expr)}" size=16> <input type=submit value="="></form>')
    if res:
        body += f"<p><b>{E(expr)} = {E(res)}</b></p>"
    body += err(note)
    body += ("<small>Use * or x to multiply, / to divide, ^ for power, % for percent. "
             "Also sqrt( ) sin( ) cos( ) tan( ) log( ) ln( ) pi.</small>")
    return page("Calculator", body)


def conv_page(v="1", f="USD", t="EGP", res="", note=""):
    units = " ".join(f"<b>{g}</b>: {' '.join(u)}<br>" for g, u in tools.UNITS.items())
    body = (f"<form method=get action=/conv>{hidden()}"
            f'<input name=v value="{E(v)}" size=6> '
            f'<input name=f value="{E(f)}" size=5> to '
            f'<input name=t value="{E(t)}" size=5> <input type=submit value=Go></form>'
            + (f"<p><b>{E(res)}</b></p>" if res else "") + err(note) +
            "<small>Currencies: any 3-letter code (USD EGP EUR SAR GBP ...).<br>"
            f"{units}</small>")
    return page("Converter", body)


def weather_page(city, note=""):
    body = [f"<form method=get action=/weather>{hidden()}"
            f'City: <input name=c value="{E(city)}" size=12> <input type=submit value=Go></form>',
            err(note)]
    if city and not note:
        try:
            w = tools.weather(city)
        except (web.FetchError, OSError, ValueError, KeyError) as e:
            body.append(err(f"Weather not available: {e}"))
        else:
            body.append(f"<b>{E(w['place'])}</b><br>Now: {w['temp']}&deg;C, {E(w['now'])}<br>"
                        f"Feels {w['feels']}&deg;C, humidity {w['hum']}%, wind {w['wind']} km/h<br><br>")
            for label, desc, lo, hi, rain in w["days"]:
                rain_txt = f", rain {rain}%" if rain else ""
                body.append(f"{label}: {lo}-{hi}&deg;C {E(desc)}{rain_txt}<br>")
    return page("Weather", "".join(body))


def news_page(note=""):
    with LOCK:
        feeds = list(STATE["feeds"])
    out = [err(note), "<b>News</b><br>"]
    for i, (name, _) in enumerate(feeds):
        out.append(f'<a href="/news/feed{q(i=i)}">{E(name)}</a> '
                   f'<small><a href="/news/del{q(i=i)}">[x]</a></small><br>')
    out.append(f"<p><small>Add a feed (RSS or Atom address):</small>"
               f"<form method=post action=/news/add>{hidden()}"
               "Name <input name=n size=10><br>Address <input name=u size=14><br>"
               "<input type=submit value=Add></form></p>")
    return page("News", "".join(out))


def feed_page(i):
    with LOCK:
        feeds = list(STATE["feeds"])
    if not 0 <= i < len(feeds):
        return news_page("That feed is gone.")
    name, url = feeds[i]
    try:
        items = tools.feed(url)
    except (web.FetchError, OSError, ValueError) as e:
        return news_page(f"{name}: {e}")
    out = [f'<b>{E(name)}</b> <small><a href="/news{q()}">all feeds</a></small><br>']
    for title, link, summary in items[:25]:
        t = E(title)
        if link:
            t = f'<a href="/web/view{q(u=link)}">{t}</a>'
        out.append(f"<p>{t}" + (f"<br><small>{E(summary[:160])}</small>" if summary else "") + "</p>")
    if not items:
        out.append("<small>No stories.</small>")
    return page(name, "".join(out))


# ---------------------------------------------------------------- YouTube

YT_INFO = {}          # id -> info dict (small cache for titles)


def yt_search_page(query="", note=""):
    body = [f"<form method=get action=/yt>{hidden()}"
            f'<input name=q value="{E(query)}" size=16> <input type=submit value=Search></form>',
            err(note)]
    if not ytube.available():
        body.append(err("YouTube needs yt-dlp and imageio-ffmpeg on the server "
                        "(pip install -r requirements.txt)."))
    elif query and not note:
        try:
            results = ytube.search(query)
        except ytube.YTError as e:
            body.append(err(str(e)))
        else:
            for r in results:
                YT_INFO.setdefault(r["id"], r)
                meta = " ".join(x for x in (ytube.mmss(r["duration"]), r["channel"][:30]) if x)
                body.append(f'<p><a href="/yt/v{q(id=r["id"])}">{E(r["title"])}</a>'
                            f"<br><small>{E(meta)}</small></p>")
            if not results:
                body.append("<small>Nothing found.</small>")
            while len(YT_INFO) > 300:
                YT_INFO.pop(next(iter(YT_INFO)))
    else:
        body.append("<small>Search, pick a video, then choose small video or audio. "
                    "The server makes a file your phone can play; short clips are "
                    "ready in a minute or two.</small>")
    return page("YouTube", "".join(body))


def yt_video_page(vid):
    i = YT_INFO.get(vid)
    if not i or "description" not in i:
        try:
            i = ytube.info(vid)
            YT_INFO[vid] = i
            while len(YT_INFO) > 300:
                YT_INFO.pop(next(iter(YT_INFO)))
        except ytube.YTError as e:
            return yt_search_page(note=str(e))
    meta = " ".join(x for x in (ytube.mmss(i.get("duration")), i.get("channel", "")) if x)
    opts = [("1", "v", "Video (small, best for the phone)"),
            ("2", "a", "Audio only (MP3)"),
            ("3", "o", "Original 360p MP4 (bigger, may not play)")]
    links = "".join(f'<a href="/yt/get{q(id=vid, k=k)}" accesskey="{n}">{n} {E(t)}</a><br>'
                    for n, k, t in opts)
    desc = E(i.get("description", "")).replace("\n", "<br>")
    return page(i["title"][:40], f"<b>{E(i['title'])}</b><br><small>{E(meta)}</small><br><br>"
                f"{links}<br><small>{desc}</small><br>"
                f'<a href="/yt{q()}">Back to search</a>')


def yt_get_page(vid, kind):
    state, msg = ytube.status(vid, kind)
    title = (YT_INFO.get(vid) or {}).get("title", vid)
    head = f"<b>{E(title)}</b><br>"
    back = f'<br><a href="/yt/v{q(id=vid)}">Back</a>'
    if state == "done":
        ext, _ = ytube.KINDS[kind]
        try:
            mb = os.path.getsize(ytube.path(vid, kind)) / 1e6
        except OSError:   # trimmed just now: build it again
            with ytube._lock:
                ytube.JOBS.pop((vid, kind), None)
            ytube.start(vid, kind, title)
            return yt_get_page(vid, kind)
        link = f"/yt/f/{vid}-{kind}.{ext}{q()}"
        return page("Ready", f"{head}<p><a href=\"{link}\" accesskey=\"5\">5 Play / save "
                    f"({mb:.1f} MB)</a></p><small>If it doesn't play, save it and open it "
                    f"from the file manager.</small>{back}")
    if state == "error":
        return page("Error", f"{head}{err(msg)}"
                    f'<a href="/yt/get{q(id=vid, k=kind, retry=1)}">Try again</a>{back}')
    words = {"queued": "Waiting for another download to finish...",
             "working": "Preparing your file... this page refreshes by itself."}
    return page("Preparing", f"{head}<p>{words.get(state, 'Starting...')}</p>"
                f'<a href="/yt/get{q(id=vid, k=kind)}">Refresh</a>{back}',
                refresh=f"10;url=/yt/get{q(id=vid, k=kind)}")


# ---------------------------------------------------------------- feature requests

_req_sync = {"t": 0}


def _github(method, path, body=None):
    import urllib.request
    req = urllib.request.Request(
        f"https://api.github.com{path}", method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Authorization": f"Bearer {GITHUB_TOKEN}", "User-Agent": "itel-hub",
                 "Accept": "application/vnd.github+json"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.loads(r.read() or b"null")


def requests_on():
    return bool(GITHUB_TOKEN and re.fullmatch(r"[\w.-]+/[\w.-]+", FEATURE_REPO))


def send_request(r):
    """Open a GitHub issue for request r (a dict in STATE["requests"]). Returns error text or ""."""
    if not requests_on():
        return "Not sent: FEATURE_REPO and GITHUB_TOKEN are not set on the server."
    first = r["text"].strip().splitlines()[0]
    title = first[:70] + ("..." if len(first) > 70 else "")
    when = time.strftime("%Y-%m-%d %H:%M UTC", time.gmtime(r["t"]))
    body = (f"{r['text']}\n\n---\nSent from the phone (itel hub, request #{r['id']}) at {when}.")
    try:
        issue = _github("POST", f"/repos/{FEATURE_REPO}/issues",
                        {"title": title, "body": body, "labels": ["phone-request"]})
    except Exception as e:
        return f"Not sent yet ({type(e).__name__}). Try again later."
    with LOCK:
        r.update(issue=issue.get("number"), url=issue.get("html_url"), state="open")
        save()
    return ""


def sync_requests():
    """Refresh open/closed state and the latest comment, at most every 5 minutes."""
    if not requests_on() or time.time() - _req_sync["t"] < 300:
        return
    _req_sync["t"] = time.time()
    try:
        issues = _github("GET", f"/repos/{FEATURE_REPO}/issues?labels=phone-request&state=all&per_page=50")
    except Exception as e:
        print("could not read requests:", type(e).__name__)
        return
    by_no = {i["number"]: i for i in issues or []}
    with LOCK:
        for r in STATE["requests"]:
            i = by_no.get(r.get("issue"))
            if i:
                r["state"] = i.get("state", r.get("state"))
                r["comments"] = i.get("comments", 0)
        save()


def requests_page(note=""):
    sync_requests()
    with LOCK:
        items = list(reversed(STATE["requests"]))
    out = [err(note), "<b>Request a feature</b><br><small>Describe what you want the hub or "
           "the phone to do. It goes to Claude as a GitHub issue.</small>",
           f"<form method=post action=/req/add>{hidden()}"
           '<textarea name=t rows=4 cols=20 style="width:98%"></textarea><br>'
           "<input type=submit value=Send></form>"]
    if not requests_on():
        out.append(err("Sending is not set up on the server yet (FEATURE_REPO, GITHUB_TOKEN). "
                       "Requests are kept here until it is."))
    for r in items:
        when = time.strftime("%d %b", time.gmtime(r["t"]))
        if r.get("issue"):
            st = "done" if r.get("state") == "closed" else "open"
            c = r.get("comments") or 0
            status = f"#{r['issue']} {st}" + (f", {c} repl{'y' if c == 1 else 'ies'}" if c else "")
        else:
            status = f'not sent <a href="/req/send{q(id=r["id"])}">send</a>'
        out.append(f"<p><small>{when} {status}</small><br>{E(r['text'][:300])}</p>")
    return page("Requests", "".join(out))


# ---------------------------------------------------------------- WeaverOS app builder

MIC_SCRIPT = """<script>
(function(){var R=window.SpeechRecognition||window.webkitSpeechRecognition;if(!R)return;
var b=document.getElementById('mic'),t=document.getElementById('t');b.style.display='inline';
b.onclick=function(){var r=new R(),base=t.value?t.value+' ':'';r.lang=navigator.language||'en-US';
r.interimResults=true;r.continuous=true;r.onresult=function(e){var s='';for(var i=0;i<e.results.length;i++)
s+=e.results[i][0].transcript;t.value=base+s;};r.onend=function(){b.value='Speak';};
r.onerror=function(e){b.value='Speak ('+e.error+')';};b.value='Listening... tap Build when done';r.start();};})();
</script>"""

_builds = {"running": 0}


def app_record(item_id):
    return next((a for a in STATE["apps"] if a["id"] == item_id), None)


def start_build(request, previous=None, parent=None):
    """Queue a build in the background. Returns (record, problem)."""
    with LOCK:
        if _builds["running"] >= 2:
            return None, "Two apps are already being built. Wait a minute and try again."
        _builds["running"] += 1
        a = {"id": new_id(), "t": time.time(), "request": request[:2000], "status": "building",
             "name": None, "code": "", "problem": None, "parent": parent}
        STATE["apps"].append(a)
        STATE["apps"] = STATE["apps"][-40:]
        save()

    def run():
        try:
            r = builder.build(request, ask_builder, previous=previous,
                              log=lambda m: print(f"build #{a['id']}: {m}"))
            update = {"status": "ready" if r["ok"] else "failed", "code": r["code"],
                      "name": r["name"], "problem": r["problem"], "tries": r["tries"]}
        except Exception as e:
            update = {"status": "failed", "problem": f"{type(e).__name__}: {e}"[:300]}
        with LOCK:
            a.update(update)
            _builds["running"] -= 1
            save()

    try:
        threading.Thread(target=run, daemon=True).start()
    except RuntimeError as e:   # cannot start a thread: undo the booking
        with LOCK:
            _builds["running"] -= 1
            a.update(status="failed", problem=f"Could not start the build ({e}).")
            save()
        return None, "The server is busy. Try again in a minute."
    return a, ""


def build_page(note=""):
    with LOCK:
        items = list(reversed(STATE["apps"]))
    out = [err(note), "<b>Build an app</b><br><small>Say or type the app you want for WeaverOS. "
           "Claude writes it, the phone's checker test-runs it, and you get a file for the "
           "phone's SD card.</small>",
           f"<form method=post action=/build/new>{hidden()}"
           '<textarea name=t id=t rows=4 cols=20 style="width:98%" '
           'placeholder="e.g. a quiz about world capitals with a high score"></textarea><br>'
           '<input type=submit value=Build> '
           '<input type=button id=mic value=Speak style="display:none"></form>', MIC_SCRIPT]
    for a in items:
        when = time.strftime("%d %b %H:%M", time.gmtime(a["t"]))
        name = a.get("name") or a["request"][:40]
        out.append(f'<p><a href="/build/app{q(id=a["id"])}">{E(name)}</a><br>'
                   f'<small>{a["status"]}, {when}</small></p>')
    return page("Build an app", "".join(out))


def app_page(a, note=""):
    name = a.get("name") or "New app"
    out = [err(note), f"<b>{E(name)}</b><br><small>You asked: {E(a['request'][:300])}</small>"]
    if a["status"] == "building":
        out.append("<p>Building... Claude is writing the app and the checker is testing it. "
                   "This page refreshes by itself (about a minute).</p>")
        return page(name, "".join(out), refresh=5)
    if a["status"] == "failed":
        out.append(err("Could not build a working app: " + (a.get("problem") or "unknown problem")))
    if a["status"] == "ready":
        fname = builder.slug(name) + ".wapp"
        out.append(f'<p><a href="/build/file{q(id=a["id"])}">Download {E(fname)}</a> '
                   f'({len(a["code"].encode())} bytes, passed the checker'
                   f'{"" if a.get("tries", 1) == 1 else " after " + str(a["tries"]) + " tries"})</p>'
                   "<p><small>Install: copy it into the <b>apps</b> folder on the phone's SD card, "
                   "then open Apps on the phone (press * there to refresh).</small></p>")
    out.append(f"<form method=post action=/build/change>{hidden()}"
               f'<input type=hidden name=id value="{a["id"]}">Change it:<br>'
               '<textarea name=t id=t rows=3 cols=20 style="width:98%"></textarea><br>'
               '<input type=submit value="Rebuild"> '
               '<input type=button id=mic value=Speak style="display:none"></form>' + MIC_SCRIPT)
    if a.get("code"):
        out.append(f'<details><summary>Code</summary><pre style="font-size:11px;white-space:pre-wrap">'
                   f'{E(a["code"])}</pre></details>')
    out.append(f'<p><small><a href="/build{q()}">All apps</a> | '
               f'<a href="/build/del{q(id=a["id"])}">Delete</a></small></p>')
    return page(name, "".join(out))


# ---------------------------------------------------------------- server

class Handler(BaseHTTPRequestHandler):
    server_version = "hub"
    sys_version = ""

    def send(self, body, status=200, location=None):
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def send_file(self, fpath, ctype):
        try:
            f = open(fpath, "rb")
        except OSError:
            return self.send(page("Gone", err("The file is gone, open the video again.")), 404)
        with f:
            self._send_file(f, ctype)

    def _send_file(self, f, ctype):
        size = os.fstat(f.fileno()).st_size
        start, end = 0, size - 1
        m = re.fullmatch(r"bytes=(\d{0,15})-(\d{0,15})", self.headers.get("Range", "").strip())
        status = 200
        if m and (m.group(1) or m.group(2)):
            if m.group(1):
                start = int(m.group(1))
                if m.group(2):
                    end = min(int(m.group(2)), size - 1)
            else:
                start = max(0, size - int(m.group(2)))
            if start > end or start >= size:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            status = 206
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(end - start + 1))
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if self.command == "HEAD":
            return
        f.seek(start)
        left = end - start + 1
        try:
            while left > 0:
                chunk = f.read(min(65536, left))
                if not chunk:
                    break
                self.wfile.write(chunk)
                left -= len(chunk)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def send_json(self, obj, status=200):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def go(self, path, **kw):
        return self.send(b"", 302, path + q(**kw))

    def params(self):
        query = urllib.parse.urlparse(self.path).query
        data = dict(urllib.parse.parse_qsl(query, keep_blank_values=True))
        if self.command == "POST":
            try:
                n = int(self.headers.get("Content-Length") or 0)
            except ValueError:
                n = 0
            ctype = (self.headers.get("Content-Type") or "").lower()
            if ctype.startswith("audio/") or ctype == "application/octet-stream":
                # A recording from the phone: keep the bytes, the key is in the query.
                self.upload = self.rfile.read(max(0, min(n, STT_MAX_BYTES)))
                return data
            raw = self.rfile.read(max(0, min(n, 100_000))).decode("utf-8", "replace")
            data.update(urllib.parse.parse_qsl(raw, keep_blank_values=True))
        return data

    def authed(self, p):
        return bool(PASSWORD) and hmac.compare_digest(p.get("s", "").encode(), token().encode())

    def do_GET(self):
        self.route()

    def do_POST(self):
        self.route()

    def do_HEAD(self):
        self.route()

    def route(self):
        path = urllib.parse.urlparse(self.path).path.rstrip("/") or "/"
        p = self.params()
        if path == "/healthz":
            return self.send(b"ok")
        if path == "/login" and self.command == "POST":
            if not PASSWORD:
                return self.send(login_page("APP_PASSWORD is not set on the server."))
            if not hmac.compare_digest(p.get("p", "").encode(), PASSWORD.encode()):
                time.sleep(1)
                return self.send(login_page("Wrong password."))
            return self.go("/")
        if path == "/api/login" and self.command == "POST":
            # The phone's Agent screen: the password once, a key back to keep.
            if not PASSWORD:
                return self.send_json({"error": "APP_PASSWORD is not set on the server."}, 503)
            if not hmac.compare_digest(p.get("p", "").encode(), PASSWORD.encode()):
                time.sleep(1)
                return self.send_json({"error": "wrong password"}, 401)
            return self.send_json({"s": token()})
        if not self.authed(p):
            if path.startswith("/api/"):
                return self.send_json({"error": "login needed"}, 401)
            return self.send(login_page())
        try:
            return self.app(path, p)
        except Exception as e:  # never show a blank page on the phone
            print("error", path, type(e).__name__, e)
            return self.send(page("Error", err(f"Something went wrong: {type(e).__name__}")))

    def app(self, path, p):
        post = self.command == "POST"
        text = p.get("t", "").strip()
        try:
            item_id = int(p.get("id", "0"))
        except ValueError:
            item_id = 0

        if path == "/":
            return self.send(home_page())

        # chat
        if path == "/chat":
            return self.send(chat_page())
        if path == "/chat/new":
            with LOCK:
                STATE["chat"] = []
                save()
            return self.go("/chat")
        if path == "/chat/send" and post:
            if not text:
                return self.go("/chat")
            with LOCK:
                history = STATE["chat"][-2 * MAX_TURNS:]
            try:
                reply = ask_ai(history + [{"role": "user", "content": text}])
            except Exception as e:
                return self.send(chat_page(f"Error: {type(e).__name__}: {e}"[:300]))
            with LOCK:
                STATE["chat"] = (STATE["chat"] + [{"role": "user", "content": text},
                                                  {"role": "assistant", "content": reply}])[-4 * MAX_TURNS:]
                save()
            return self.go("/chat")

        # web
        if path == "/web":
            return self.send(web_home())
        if path == "/web/go":
            u = p.get("u", "").strip()
            if not u:
                return self.go("/web")
            return self.go("/web/view", u=web.normalize(u) or web.search_url(u))
        if path == "/web/view":
            u = p.get("u", "")
            try:
                n = int(p.get("n", "0"))
            except ValueError:
                n = 0
            return self.send(web_view(u, n, p.get("r") == "1"))
        if path == "/web/form":
            action = p.get("_a", "")
            fields = [(k[2:], v) for k, v in p.items() if k.startswith("f_")]
            sep = "&" if "?" in action else "?"
            target = action.split("#")[0] + sep + urllib.parse.urlencode(fields)
            return self.go("/web/view", u=target)
        if path == "/web/mark":
            u = p.get("u", "")
            with LOCK:
                hit = WEB_CACHE.get(u)
                name = (hit[1]["title"] if hit else u)[:60]
                if u and not any(b["url"] == u for b in STATE["bookmarks"]):
                    STATE["bookmarks"].append({"id": new_id(), "name": name, "url": u})
                    save()
            return self.go("/web")
        if path == "/web/unmark":
            with LOCK:
                STATE["bookmarks"] = [b for b in STATE["bookmarks"] if b["id"] != item_id]
                save()
            return self.go("/web")

        # notes
        if path == "/notes":
            return self.send(notes_page())
        if path == "/notes/add" and post:
            if text:
                with LOCK:
                    STATE["notes"].append({"id": new_id(), "t": time.time(), "text": text[:5000]})
                    save()
            return self.go("/notes")
        if path == "/notes/del":
            with LOCK:
                STATE["notes"] = [n for n in STATE["notes"] if n["id"] != item_id]
                save()
            return self.go("/notes")

        # to-do
        if path == "/todo":
            return self.send(todo_page())
        if path == "/todo/add" and post:
            if text:
                with LOCK:
                    STATE["todos"].append({"id": new_id(), "text": text[:300], "done": False})
                    save()
            return self.go("/todo")
        if path in ("/todo/toggle", "/todo/del", "/todo/clear"):
            with LOCK:
                if path == "/todo/toggle":
                    for t in STATE["todos"]:
                        if t["id"] == item_id:
                            t["done"] = not t["done"]
                elif path == "/todo/del":
                    STATE["todos"] = [t for t in STATE["todos"] if t["id"] != item_id]
                else:
                    STATE["todos"] = [t for t in STATE["todos"] if not t["done"]]
                save()
            return self.go("/todo")

        # tools
        if path == "/calc":
            e = p.get("e", "")
            if not e:
                return self.send(calc_page())
            try:
                return self.send(calc_page(e, tools.calc(e)))
            except tools.CalcError as x:
                return self.send(calc_page(e, note=str(x)))
        if path == "/conv":
            v, f, t = p.get("v", ""), p.get("f", "").strip(), p.get("t", "").strip()
            if not v:
                return self.send(conv_page())
            try:
                return self.send(conv_page(v, f, t, tools.convert(v, f, t)))
            except (tools.CalcError, web.FetchError, OSError, ValueError) as x:
                return self.send(conv_page(v, f, t, note=str(x)))
        if path == "/weather":
            c = p.get("c", "").strip()
            with LOCK:
                if c and c != STATE["city"]:
                    STATE["city"] = c[:60]
                    save()
                city = STATE["city"]
            return self.send(weather_page(city))

        # news
        if path == "/news":
            return self.send(news_page())
        if path == "/news/feed":
            try:
                return self.send(feed_page(int(p.get("i", "-1"))))
            except ValueError:
                return self.go("/news")
        if path == "/news/add" and post:
            name, u = p.get("n", "").strip()[:40], p.get("u", "").strip()
            u = web.normalize(u) or ""
            if not u:
                return self.send(news_page("Type the feed's address."))
            with LOCK:
                STATE["feeds"].append([name or u[:40], u])
                save()
            return self.go("/news")
        if path == "/news/del":
            try:
                i = int(p.get("i", "-1"))
            except ValueError:
                i = -1
            with LOCK:
                if 0 <= i < len(STATE["feeds"]):
                    del STATE["feeds"][i]
                    save()
            return self.go("/news")

        # feature requests
        if path == "/req":
            return self.send(requests_page())
        if path == "/req/add" and post:
            if not text:
                return self.go("/req")
            with LOCK:
                r = {"id": new_id(), "t": time.time(), "text": text[:4000]}
                STATE["requests"].append(r)
                STATE["requests"] = STATE["requests"][-100:]
                save()
            problem = send_request(r)
            return self.send(requests_page(problem)) if problem else self.go("/req")
        if path == "/req/send":
            with LOCK:
                r = next((x for x in STATE["requests"] if x["id"] == item_id and not x.get("issue")), None)
            problem = send_request(r) if r else ""
            return self.send(requests_page(problem)) if problem else self.go("/req")

        # Voice typing for the phone's Agent screen: a recording in, its words out.
        if path == "/api/dictate" and post:
            audio = getattr(self, "upload", b"")
            if len(audio) < 64:
                return self.send_json({"error": "no recording"}, 400)
            words, problem = transcribe(audio)
            if problem:
                return self.send_json({"error": problem}, 503)
            return self.send_json({"text": words})

        # WeaverOS app builder
        if path == "/build":
            return self.send(build_page())
        if path in ("/build/new", "/api/build") and post:
            if not text:
                return self.send_json({"error": "empty request"}, 400) if path.startswith("/api") \
                    else self.send(build_page("Say or type what the app should do."))
            a, problem = start_build(text)
            if path.startswith("/api"):
                return self.send_json({"error": problem}, 429) if problem else self.send_json({"id": a["id"]})
            return self.send(build_page(problem)) if problem else self.go("/build/app", id=a["id"])
        if path == "/build/change" and post:
            with LOCK:
                old = app_record(item_id)
            if not old:
                return self.go("/build")
            if not text:
                return self.send(app_page(old, "Say or type what to change."))
            if old["status"] == "building":
                return self.go("/build/app", id=old["id"])
            if old.get("code"):
                a, problem = start_build(text, previous=old["code"], parent=old["id"])
            else:   # nothing usable yet: build again with both requests
                a, problem = start_build(old["request"] + ". " + text, parent=old["id"])
            if not a:
                return self.send(app_page(old, problem))
            return self.go("/build/app", id=a["id"])
        if path in ("/build/app", "/build/file", "/build/del", "/api/app"):
            with LOCK:
                a = app_record(item_id)
                if a and path == "/build/del":
                    STATE["apps"].remove(a)
                    save()
                a = dict(a) if a else None
            if path == "/api/app":
                if not a:
                    return self.send_json({"error": "no such app"}, 404)
                return self.send_json({k: a.get(k) for k in ("id", "status", "name", "code", "problem")})
            if not a or path == "/build/del":
                return self.go("/build")
            if path == "/build/app":
                return self.send(app_page(a))
            if a["status"] != "ready":
                return self.go("/build/app", id=a["id"])
            body = a["code"].encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Disposition",
                             f'attachment; filename="{builder.slug(a.get("name"))}.wapp"')
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)
            return None

        # YouTube
        if path == "/yt":
            return self.send(yt_search_page(p.get("q", "").strip()[:100]))
        vid = p.get("id", "")
        if path in ("/yt/v", "/yt/get") and not ytube.ID_RE.match(vid):
            return self.go("/yt")
        if path == "/yt/v":
            return self.send(yt_video_page(vid))
        if path == "/yt/get":
            kind = p.get("k", "v")
            if kind not in ytube.KINDS:
                return self.go("/yt")
            if p.get("retry") == "1":
                with ytube._lock:
                    j = ytube.JOBS.get((vid, kind))
                    if j and j["state"] == "error":
                        del ytube.JOBS[(vid, kind)]
                if ytube.status(vid, kind)[0] is None and ytube.available():
                    ytube.start(vid, kind, (YT_INFO.get(vid) or {}).get("title", ""))
                return self.go("/yt/get", id=vid, k=kind)   # so refreshes don't retry again
            if ytube.status(vid, kind)[0] is None:
                if not ytube.available():
                    return self.send(yt_search_page(note="YouTube is not set up on the server."))
                ytube.start(vid, kind, (YT_INFO.get(vid) or {}).get("title", ""))
            return self.send(yt_get_page(vid, kind))
        m = re.match(r"^/yt/f/([A-Za-z0-9_-]{11})-([vao])\.(3gp|mp3|mp4)$", path)
        if m and ytube.KINDS[m.group(2)][0] == m.group(3):
            fpath = ytube.path(m.group(1), m.group(2))
            if os.path.exists(fpath):
                ytube.touch(fpath)
                return self.send_file(fpath, ytube.KINDS[m.group(2)][1])
            return self.go("/yt/get", id=m.group(1), k=m.group(2))

        return self.send(page("Not found", "Not found."), 404)

    def log_message(self, fmt, *args):
        # never log the access key or what was typed
        print(self.command, urllib.parse.urlparse(self.path).path, args[1] if len(args) > 1 else "")


def main():
    load()
    port = int(os.environ.get("PORT", "8000"))
    print(f"itel hub on port {port}, provider={PROVIDER}, data={DATA_DIR}")
    if not PASSWORD:
        print("WARNING: APP_PASSWORD is not set; nobody can log in.")
    ThreadingHTTPServer(("0.0.0.0", port), Handler).serve_forever()


if __name__ == "__main__":
    main()
