"""YouTube for the phone: search, then get a small video or audio file that the
stock media player can play (it decodes MPEG-4 part 2 / H.263, H.264 baseline,
AAC and MP3; see docs/history.md).

yt-dlp finds and downloads the video on the server; ffmpeg (bundled through
imageio-ffmpeg) turns it into:
  v  3GP: MPEG-4 part 2, at most 240x180, 15 fps, AAC mono  (best for the phone)
  a  MP3: mono 64 kbit/s                                     (music, podcasts)
  o  MP4: YouTube's own 360p file, no conversion             (may be too big to play)

Jobs run one at a time in the background, because free hosts have little CPU.
YouTube sometimes blocks cloud servers ("confirm you're not a bot"); setting
YT_COOKIES (a cookies.txt export from a logged-in browser) usually fixes it.
"""

import os
import re
import shutil
import subprocess
import tempfile
import threading
import time

CACHE = os.environ.get("YT_CACHE", os.path.join(tempfile.gettempdir(), "itel-hub-yt"))
CACHE_BYTES = int(os.environ.get("YT_CACHE_MB", "400")) * 1024 * 1024
MAX_VIDEO_SEC = int(os.environ.get("YT_MAX_VIDEO_MIN", "20")) * 60
MAX_AUDIO_SEC = int(os.environ.get("YT_MAX_AUDIO_MIN", "90")) * 60
KINDS = {"v": ("3gp", "video/3gpp"), "a": ("mp3", "audio/mpeg"), "o": ("mp4", "video/mp4")}
ID_RE = re.compile(r"\A[A-Za-z0-9_-]{11}\Z")

JOBS = {}                  # (id, kind) -> {"state", "err", "t", "title"}
_lock = threading.Lock()
_work = threading.Semaphore(1)
_cookie_file = None


class YTError(Exception):
    pass


def available():
    try:
        import yt_dlp  # noqa: F401
    except ImportError:
        return False
    return ffmpeg() is not None


def ffmpeg():
    try:
        import imageio_ffmpeg
        return imageio_ffmpeg.get_ffmpeg_exe()
    except Exception:
        return shutil.which("ffmpeg")


def _opts(**kw):
    global _cookie_file
    o = {"quiet": True, "no_warnings": True, "noplaylist": True,
         "socket_timeout": 20, "retries": 2, "cachedir": False}
    cookies = os.environ.get("YT_COOKIES", "").strip()
    if cookies:
        if _cookie_file is None:
            fd, _cookie_file = tempfile.mkstemp(suffix=".txt")
            with os.fdopen(fd, "w") as f:
                f.write(cookies.replace("\\n", "\n") + "\n")
        o["cookiefile"] = _cookie_file
    try:  # the deno pip package; yt-dlp needs a JS runtime for YouTube
        import deno
        o["js_runtimes"] = {"deno": {"path": deno.find_deno_bin()}}
    except Exception:
        pass
    o.update(kw)
    return o


def _friendly(e):
    msg = str(e)
    if "Private video" in msg:
        return "This video is private."
    if "age" in msg.lower() and "confirm" in msg.lower():
        return "This video is age-restricted (needs YT_COOKIES on the server)."
    if "confirm you" in msg and "bot" in msg or "Sign in" in msg:
        return ("YouTube is blocking the server right now. Setting YT_COOKIES on the "
                "server usually fixes it (see the README).")
    if "Private video" in msg or "unavailable" in msg.lower():
        return "This video is not available."
    msg = re.sub(r"\x1b\[[0-9;]*m", "", msg).replace("ERROR: ", "")
    return msg[:200]


def search(q, n=12):
    import yt_dlp
    try:
        with yt_dlp.YoutubeDL(_opts(extract_flat="in_playlist", skip_download=True)) as y:
            info = y.extract_info(f"ytsearch{n}:{q}", download=False)
    except Exception as e:
        raise YTError(_friendly(e))
    out = []
    for e in (info or {}).get("entries") or []:
        vid = e.get("id") or ""
        if ID_RE.match(vid):
            out.append({"id": vid, "title": e.get("title") or vid,
                        "duration": e.get("duration"),
                        "channel": e.get("channel") or e.get("uploader") or ""})
    return out


def info(vid):
    import yt_dlp
    try:
        with yt_dlp.YoutubeDL(_opts(skip_download=True)) as y:
            i = y.extract_info(f"https://www.youtube.com/watch?v={vid}", download=False)
    except Exception as e:
        raise YTError(_friendly(e))
    return {"id": vid, "title": i.get("title") or vid, "duration": i.get("duration"),
            "channel": i.get("channel") or i.get("uploader") or "",
            "live": bool(i.get("is_live")),
            "description": (i.get("description") or "")[:600]}


def path(vid, kind):
    return os.path.join(CACHE, f"{vid}-{kind}.{KINDS[kind][0]}")


def status(vid, kind):
    """("done", None) / ("working", None) / ("queued", None) / ("error", msg) / (None, None)"""
    if os.path.exists(path(vid, kind)):
        return "done", None
    with _lock:
        j = JOBS.get((vid, kind))
        if j and j["state"] == "done":     # the file was trimmed since: start over
            del JOBS[(vid, kind)]
            j = None
    if not j:
        return None, None
    return j["state"], j.get("err")


def start(vid, kind, title=""):
    if not ID_RE.match(vid) or kind not in KINDS:
        raise YTError("Bad video id.")
    with _lock:
        j = JOBS.get((vid, kind))
        if os.path.exists(path(vid, kind)) or (j and j["state"] in ("queued", "working")):
            return
        JOBS[(vid, kind)] = {"state": "queued", "t": time.time(), "title": title}
    threading.Thread(target=_run, args=(vid, kind), daemon=True).start()


def _set(vid, kind, **kw):
    with _lock:
        JOBS[(vid, kind)].update(kw)


def _run(vid, kind):
    with _work:
        _set(vid, kind, state="working", t=time.time())
        work = None
        try:
            work = tempfile.mkdtemp(prefix="yt-", dir=_ensure_cache())
            _make(vid, kind, work)
            _set(vid, kind, state="done")
        except Exception as e:
            _set(vid, kind, state="error", err=e.args[0] if isinstance(e, YTError) else _friendly(e))
        finally:
            if work:
                shutil.rmtree(work, ignore_errors=True)
            _trim(keep=path(vid, kind))
        with _lock:   # forget old finished jobs
            for key in [k for k, j in JOBS.items()
                        if j["state"] in ("done", "error") and time.time() - j["t"] > 3600]:
                del JOBS[key]


def _ensure_cache():
    os.makedirs(CACHE, exist_ok=True)
    return CACHE


def _make(vid, kind, work):
    import yt_dlp
    limit = MAX_AUDIO_SEC if kind == "a" else MAX_VIDEO_SEC

    def too_long(i, *, incomplete=False):
        d = i.get("duration")
        if i.get("is_live"):
            return "Live streams can't be saved."
        if d and d > limit:
            return f"Too long (limit {limit // 60} minutes)."
        return None

    if kind == "a":
        fmt = "bestaudio[abr<=160]/bestaudio/18/best"
    elif kind == "o":
        fmt = "18/best[ext=mp4][height<=360][vcodec!=none][acodec!=none]"
    else:
        fmt = ("18/best[height<=360][vcodec!=none][acodec!=none]/"
               "worst[height>=144][vcodec!=none][acodec!=none]")
    opts = _opts(format=fmt, outtmpl=os.path.join(work, "src.%(ext)s"),
                 match_filter=too_long, max_filesize=200 * 1024 * 1024)
    try:
        with yt_dlp.YoutubeDL(opts) as y:
            i = y.extract_info(f"https://www.youtube.com/watch?v={vid}", download=True)
    except Exception as e:
        raise YTError(_friendly(e))
    src = [f for f in os.listdir(work) if f.startswith("src.") and not f.endswith(".part")]
    if not src:
        size = (i or {}).get("filesize") or (i or {}).get("filesize_approx")
        if size and size > opts["max_filesize"]:
            raise YTError("This video is too big to download.")
        raise YTError(too_long(i or {}) or "Could not download this video.")
    src = os.path.join(work, src[0])
    out = os.path.join(work, "out." + KINDS[kind][0])

    if kind == "o":
        if not src.endswith(".mp4"):
            raise YTError("No MP4 version of this video; use the small video instead.")
        shutil.move(src, out)
    else:
        ff = ffmpeg()
        if not ff:
            raise YTError("ffmpeg is missing on the server.")
        if kind == "v":
            args = ["-map", "0:v:0", "-map", "0:a:0?", "-vf", "scale='if(gte(iw/ih,4/3),min(240,iw),-2)':"
                           "'if(gte(iw/ih,4/3),-2,min(180,ih))',setsar=1,fps=15",
                    "-c:v", "mpeg4", "-q:v", "7", "-g", "45", "-bf", "0",
                    "-c:a", "aac", "-ac", "1", "-ar", "22050", "-b:a", "48k",
                    "-movflags", "+faststart", "-f", "3gp"]
        else:
            args = ["-vn", "-c:a", "libmp3lame", "-ac", "1", "-ar", "44100", "-b:a", "64k",
                    "-f", "mp3"]
        cmd = [ff, "-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-threads", "1",
               "-i", src, "-threads", "1",
               "-t", str(limit), *args, out]
        try:
            r = subprocess.run(cmd, capture_output=True, timeout=limit * 3 + 120)
        except subprocess.TimeoutExpired:
            raise YTError("Converting took too long.")
        if r.returncode != 0 or not os.path.exists(out):
            raise YTError("Converting failed: " + r.stderr.decode("utf-8", "replace")[-160:])
    os.replace(out, path(vid, kind))


def touch(p):
    """Mark a cache file as used (atime is not reliable on every mount)."""
    try:
        os.utime(p)
    except OSError:
        pass


def _trim(keep=None):
    """Delete the least recently used files when the cache is over its size."""
    try:
        files = [os.path.join(CACHE, f) for f in os.listdir(CACHE)
                 if os.path.isfile(os.path.join(CACHE, f))]
    except OSError:
        return
    files = [f for f in files if f != keep]
    files.sort(key=lambda f: os.path.getmtime(f))
    total = sum(os.path.getsize(f) for f in files) + (
        os.path.getsize(keep) if keep and os.path.exists(keep) else 0)
    while files and total > CACHE_BYTES:
        f = files.pop(0)
        total -= os.path.getsize(f)
        try:
            os.remove(f)
        except OSError:
            pass


def mmss(sec):
    if not sec:
        return ""
    sec = int(sec)
    h, m, s = sec // 3600, sec // 60 % 60, sec % 60
    return f"{h}:{m:02}:{s:02}" if h else f"{m}:{s:02}"
