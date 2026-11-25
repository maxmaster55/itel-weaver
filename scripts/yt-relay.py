#!/usr/bin/env python3
"""WeaverOS YouTube Relay (yt-relay): ultra-low-bandwidth proxy & transcoder.

Runs on the owner's relay host (bound to 127.0.0.1:8790 by default) and is
reached from the phone encrypted over its existing SSH tunnel via
`-L 127.0.0.1:8790:127.0.0.1:8790` in remote-link.sh (zero public ports!).

Supports `--upstream http://<tailscale-ip>:8790` so a cloud relay (like dubai-vm)
can serve /search, /info, /thumb locally while delegating /audio and /video media
extraction + transcoding to a residential Tailscale peer (zero cookies needed!).

Endpoints:
  GET /health
  GET /search?q=<query>&n=15
  GET /info?id=<videoId>
  GET /thumb?id=<videoId>&w=72&h=42
  GET /audio?id=<videoId>&q=edge|wifi&start=<sec>   -> mono 22050 Hz MP3 stream
  GET /video?id=<videoId>&q=edge|wifi&start=<sec>   -> WYT1 interleaved MP3 + JPEG stream
"""

import argparse
import glob
import json
import os
import queue
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

INNERTUBE_UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
VID_RE = re.compile(r"^[A-Za-z0-9_-]{11}$")

THUMB_CACHE = {}
THUMB_LOCK = threading.Lock()
URL_CACHE = {}  # id -> (ts, audio_url, video_url, dur_s)
URL_LOCK = threading.Lock()
STREAM_SEM = threading.Semaphore(3)  # cap concurrent ffmpeg transcodes

COOKIES_PATH = None
UPSTREAM_URL = None
YT_DLP_BIN = None
FFMPEG_BIN = None


def find_bin(name):
    if name == "yt-dlp" and YT_DLP_BIN:
        return YT_DLP_BIN
    if name == "ffmpeg" and FFMPEG_BIN:
        return FFMPEG_BIN
    cands = [
        shutil.which(name),
        os.path.expanduser(f"~/.local/bin/{name}"),
        f"/usr/local/bin/{name}",
        f"/usr/bin/{name}",
    ]
    # Also find Nix store binaries on NixOS if not on PATH
    if os.path.isdir("/nix/store"):
        cands.extend(sorted(glob.glob(f"/nix/store/*{name}*/bin/{name}"), reverse=True)[:4])
    for p in cands:
        if p and os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    return None


def cookies_file():
    for p in (
        COOKIES_PATH,
        os.environ.get("YT_COOKIES"),
        os.path.expanduser("~/.config/yt-relay/cookies.txt"),
    ):
        if p and os.path.isfile(p) and os.path.getsize(p) > 0:
            return p
    return None


def kill_proc_tree(proc):
    if proc is None:
        return
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except Exception:
        try:
            proc.kill()
        except Exception:
            pass
    try:
        proc.wait(timeout=2)
    except Exception:
        pass


def text_of(v):
    if isinstance(v, str):
        return v
    if isinstance(v, dict):
        if "simpleText" in v:
            return str(v["simpleText"])
        if "runs" in v and isinstance(v["runs"], list):
            return "".join(str(r.get("text", "")) for r in v["runs"] if isinstance(r, dict))
        if "content" in v:
            return str(v["content"])
    return ""


def parse_dur_s(s):
    parts = [p for p in str(s).strip().split(":") if p.isdigit()]
    if len(parts) < 2:
        return 0
    total = 0
    for p in parts:
        total = total * 60 + int(p)
    return total


def innertube_post(endpoint, body):
    req = urllib.request.Request(
        f"https://www.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false",
        data=json.dumps(body).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "User-Agent": INNERTUBE_UA,
            "Origin": "https://www.youtube.com",
            "Referer": "https://www.youtube.com/",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.loads(r.read().decode("utf-8", "replace"))


def collect_videos(node, out, seen, limit=15):
    if len(out) >= limit:
        return
    if isinstance(node, dict):
        for k in ("videoRenderer", "compactVideoRenderer"):
            vr = node.get(k)
            if isinstance(vr, dict):
                vid = vr.get("videoId", "")
                if VID_RE.match(vid) and vid not in seen:
                    title = text_of(vr.get("title", ""))
                    if title:
                        seen.add(vid)
                        dur = text_of(vr.get("lengthText", ""))
                        out.append({
                            "id": vid,
                            "title": title,
                            "channel": text_of(vr.get("ownerText") or vr.get("shortBylineText") or vr.get("longBylineText") or ""),
                            "duration": dur,
                            "duration_s": parse_dur_s(dur),
                            "views": text_of(vr.get("shortViewCountText") or vr.get("viewCountText") or ""),
                            "published": text_of(vr.get("publishedTimeText") or ""),
                        })
                        if len(out) >= limit:
                            return
        for v in node.values():
            collect_videos(v, out, seen, limit)
    elif isinstance(node, list):
        for v in node:
            collect_videos(v, out, seen, limit)


def yt_search(query, limit=15):
    data = innertube_post("search", {
        "context": {"client": {"clientName": "WEB", "clientVersion": "2.20240718.01.00", "hl": "en", "gl": "US"}},
        "query": query,
    })
    items = []
    collect_videos(data, items, set(), limit=limit)
    return items


def yt_info(vid):
    data = innertube_post("next", {
        "context": {"client": {"clientName": "WEB", "clientVersion": "2.20240718.01.00", "hl": "en", "gl": "US"}},
        "videoId": vid,
    })
    info = {"id": vid, "title": "", "channel": "", "views": "", "description": "", "duration": "", "duration_s": 0, "related": []}

    def walk(node):
        if isinstance(node, dict):
            p = node.get("videoPrimaryInfoRenderer")
            if isinstance(p, dict):
                if not info["title"]:
                    info["title"] = text_of(p.get("title", ""))
                if not info["views"]:
                    vc = p.get("viewCount", {}).get("videoViewCountRenderer", {})
                    info["views"] = text_of(vc.get("shortViewCount") or vc.get("viewCount") or "")
            s = node.get("videoSecondaryInfoRenderer")
            if isinstance(s, dict):
                if not info["channel"]:
                    info["channel"] = text_of(s.get("owner", {}).get("videoOwnerRenderer", {}).get("title", ""))
                if not info["description"]:
                    info["description"] = text_of(s.get("attributedDescription") or s.get("description") or "")
            for v in node.values():
                walk(v)
        elif isinstance(node, list):
            for v in node:
                walk(v)

    walk(data)
    rel = []
    collect_videos(data, rel, {vid}, limit=12)
    info["related"] = rel
    return info


def is_direct_proto(f):
    proto = str(f.get("protocol") or "")
    return proto in ("https", "http", "m3u8_native", "m3u8")


def resolve_media_urls(vid, need_video=False):
    now = time.time()
    with URL_LOCK:
        cached = URL_CACHE.get(vid)
        if cached and now - cached[0] < 900:
            if not need_video or cached[2]:
                return cached[1], cached[2], cached[3]

    ytdlp = find_bin("yt-dlp")
    if not ytdlp:
        raise RuntimeError("yt-dlp not installed on relay")

    url = f"https://www.youtube.com/watch?v={vid}"
    cmd = [ytdlp, "--no-playlist", "--no-warnings", "-J"]
    cf = cookies_file()
    if cf:
        cmd += ["--cookies", cf]
    cmd.append(url)
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=35)
    if proc.returncode != 0:
        err = proc.stderr.strip().splitlines()[-1] if proc.stderr.strip() else "yt-dlp failed"
        if "Sign in to confirm" in proc.stderr or "not a bot" in proc.stderr:
            raise RuntimeError("Relay needs YouTube cookies (~/.config/yt-relay/cookies.txt)")
        raise RuntimeError(err)

    meta = json.loads(proc.stdout)
    dur_s = int(meta.get("duration") or 0)
    fmts = [f for f in (meta.get("formats") or []) if f.get("url") and is_direct_proto(f)]

    # Prefer non-dubbed, non-HLS direct audio first, then HLS audio, lowest bitrate >= 24k
    aud_cands = [f for f in fmts if f.get("acodec") not in (None, "none") and f.get("vcodec") in (None, "none")]
    aud_cands.sort(key=lambda f: (
        1 if "dubbed" in str(f.get("format_note") or "").lower() or "dubbed" in str(f.get("url") or "").lower() else 0,
        0 if str(f.get("protocol") or "") in ("https", "http") else 1,
        abs((f.get("abr") or 48) - 48),
    ))
    audio_url = aud_cands[0]["url"] if aud_cands else None

    # Lowest-bandwidth video stream (144p..360p)
    vid_cands = [f for f in fmts if f.get("vcodec") not in (None, "none") and (f.get("height") or 9999) <= 360]
    vid_cands.sort(key=lambda f: (
        0 if str(f.get("protocol") or "") in ("https", "http") else 1,
        f.get("height") or 9999,
        f.get("tbr") or 9999,
    ))
    video_url = vid_cands[0]["url"] if vid_cands else None

    # Fallback: combined muxed stream (e.g. itag 18 360p mp4)
    if not audio_url or (need_video and not video_url):
        mux = [f for f in fmts if f.get("acodec") not in (None, "none") and f.get("vcodec") not in (None, "none")]
        mux.sort(key=lambda f: (0 if str(f.get("protocol") or "") in ("https", "http") else 1, f.get("height") or 9999))
        if mux:
            audio_url = audio_url or mux[0]["url"]
            video_url = video_url or mux[0]["url"]

    if not audio_url:
        raise RuntimeError("No playable audio stream found")

    with URL_LOCK:
        if len(URL_CACHE) > 64:
            URL_CACHE.clear()
        URL_CACHE[vid] = (now, audio_url, video_url or audio_url, dur_s)
    return audio_url, video_url or audio_url, dur_s


def get_thumb_bytes(vid, w, h):
    key = (vid, w, h)
    with THUMB_LOCK:
        if key in THUMB_CACHE:
            return THUMB_CACHE[key]
    req = urllib.request.Request(f"https://i.ytimg.com/vi/{vid}/mqdefault.jpg", headers={"User-Agent": INNERTUBE_UA})
    with urllib.request.urlopen(req, timeout=15) as r:
        raw = r.read()
    ffmpeg = find_bin("ffmpeg")
    out = raw
    if ffmpeg and w > 0 and h > 0:
        cmd = [
            ffmpeg, "-hide_banner", "-loglevel", "error",
            "-i", "pipe:0",
            "-vf", f"scale={w}:{h}:force_original_aspect_ratio=decrease",
            "-q:v", "12", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1",
        ]
        p = subprocess.run(cmd, input=raw, capture_output=True, timeout=10)
        if p.returncode == 0 and len(p.stdout) > 200:
            out = p.stdout
    with THUMB_LOCK:
        if len(THUMB_CACHE) > 128:
            THUMB_CACHE.clear()
        THUMB_CACHE[key] = out
    return out


def upstream_ok():
    if not UPSTREAM_URL:
        return False
    try:
        with urllib.request.urlopen(f"{UPSTREAM_URL}/health", timeout=3) as r:
            d = json.loads(r.read())
            return bool(d.get("ok") and d.get("yt_dlp") and d.get("ffmpeg"))
    except Exception:
        return False


def ffmpeg_input_args(url, start):
    args = [
        "-hide_banner", "-loglevel", "error",
        "-probesize", "65536", "-analyzeduration", "1000000",
        "-protocol_whitelist", "file,http,https,tcp,tls,crypto",
        "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5",
    ]
    if start > 0:
        args += ["-ss", str(start)]
    args += ["-i", url]
    return args


class StableServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    timeout = 35

    def log_message(self, fmt, *args):
        sys.stderr.write(f"[yt-relay] {self.address_string()} - {fmt % args}\n")
        sys.stderr.flush()

    def send_json(self, code, obj):
        body = json.dumps(obj, separators=(",", ":")).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    # Streamed bodies (/audio, /video) are sent chunked: the last, empty chunk
    # is written only when the stream really ended, so the phone can tell
    # the end of a track from a dropped tunnel (both close the connection).
    def start_chunked(self, ctype, code=200):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Transfer-Encoding", "chunked")
        self.send_header("Connection", "close")
        self.end_headers()

    def write_chunk(self, data):
        if data:  # an empty chunk would end the body
            self.wfile.write(b"%x\r\n" % len(data) + data + b"\r\n")
            self.wfile.flush()

    def end_chunked(self):
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()

    def proxy_upstream(self):
        """Stream response directly from --upstream residential relay."""
        target = f"{UPSTREAM_URL}{self.path}"
        req = urllib.request.Request(target, headers={"User-Agent": "WeaverOS-yt-relay/1"})
        sent = False  # a response has begun: never fall back onto it
        try:
            with urllib.request.urlopen(req, timeout=45) as resp:
                ct = resp.headers.get("Content-Type", "application/octet-stream")
                cl = resp.headers.get("Content-Length")
                # an upstream that frames its body (chunked: http.client raises
                # IncompleteRead on a cut) is passed on chunked, with the end
                # marker only after a clean end; an unframed (old) upstream
                # stays unframed, so its cut is not dressed up as an end
                chunked = bool(resp.chunked) and not cl
                sent = True
                if chunked:
                    self.start_chunked(ct, resp.status)
                else:
                    self.send_response(resp.status)
                    self.send_header("Content-Type", ct)
                    if cl:
                        self.send_header("Content-Length", cl)
                    self.send_header("Connection", "close")
                    self.end_headers()
                while True:
                    chunk = resp.read(2048)
                    if not chunk:
                        break
                    if chunked:
                        self.write_chunk(chunk)
                    else:
                        self.wfile.write(chunk)
                        self.wfile.flush()
                if chunked:
                    self.end_chunked()
            return True
        except urllib.error.HTTPError as e:
            body = e.read()
            self.send_response(e.code)
            self.send_header("Content-Type", e.headers.get("Content-Type", "application/json"))
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)
            return True
        except (BrokenPipeError, ConnectionResetError):
            return True
        except Exception as e:
            if sent:
                # cut mid-body: close without the end marker (the phone resumes)
                sys.stderr.write(f"[yt-relay] upstream cut ({e})\n")
                self.close_connection = True
                return True
            sys.stderr.write(f"[yt-relay] upstream failed ({e}), falling back locally\n")
            return False

    def do_GET(self):
        parsed = urllib.parse.urlsplit(self.path)
        qs = urllib.parse.parse_qs(parsed.query)
        q1 = lambda k, d="": (qs.get(k) or [d])[0]

        try:
            if parsed.path == "/health":
                up = upstream_ok()
                self.send_json(200, {
                    "ok": True,
                    "yt_dlp": bool(find_bin("yt-dlp")) or up,
                    "ffmpeg": bool(find_bin("ffmpeg")) or up,
                    "cookies": bool(cookies_file()),
                    "upstream": up,
                })
                return

            if parsed.path == "/search":
                q = q1("q").strip()
                n = max(1, min(25, int(q1("n", "15") or 15)))
                if not q:
                    self.send_json(400, {"error": "missing q"})
                    return
                self.send_json(200, {"items": yt_search(q, n)})
                return

            if parsed.path == "/info":
                vid = q1("id").strip()
                if not VID_RE.match(vid):
                    self.send_json(400, {"error": "bad id"})
                    return
                self.send_json(200, yt_info(vid))
                return

            if parsed.path == "/thumb":
                vid = q1("id").strip()
                if not VID_RE.match(vid):
                    self.send_json(400, {"error": "bad id"})
                    return
                w = max(32, min(320, int(q1("w", "72") or 72)))
                h = max(24, min(240, int(q1("h", "42") or 42)))
                img = get_thumb_bytes(vid, w, h)
                self.send_response(200)
                self.send_header("Content-Type", "image/jpeg")
                self.send_header("Content-Length", str(len(img)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(img)
                return

            if parsed.path in ("/audio", "/video"):
                if UPSTREAM_URL and self.proxy_upstream():
                    return
                if parsed.path == "/audio":
                    self.handle_audio(q1)
                else:
                    self.handle_video(q1)
                return

            self.send_json(404, {"error": "not found"})
        except (BrokenPipeError, ConnectionResetError, socket.timeout):
            pass
        except Exception as e:
            try:
                self.send_json(500, {"error": str(e)})
            except Exception:
                pass

    def handle_audio(self, q1):
        vid = q1("id").strip()
        if not VID_RE.match(vid):
            self.send_json(400, {"error": "bad id"})
            return
        ffmpeg = find_bin("ffmpeg")
        if not ffmpeg:
            self.send_json(503, {"error": "ffmpeg not installed on relay"})
            return
        q = q1("q", "edge").lower()
        start = max(0, int(q1("start", "0") or 0))
        bitrate = "64k" if q == "wifi" else "24k"
        audio_url, _, _ = resolve_media_urls(vid, need_video=False)

        with STREAM_SEM:
            cmd = [ffmpeg] + ffmpeg_input_args(audio_url, start) + [
                "-vn", "-ac", "1", "-ar", "22050", "-b:a", bitrate,
                "-flush_packets", "1", "-f", "mp3", "pipe:1",
            ]
            proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
            try:
                first = proc.stdout.read(2048)
                if not first:
                    self.send_json(502, {"error": "Audio transcode produced no data"})
                    return
                self.start_chunked("audio/mpeg")
                self.write_chunk(first)
                while True:
                    chunk = proc.stdout.read(2048)
                    if not chunk:
                        break
                    self.write_chunk(chunk)
                # ffmpeg failing mid-stream (upstream URL expired, network)
                # also ends its output: only a clean exit is the track's end
                if proc.wait(timeout=10) == 0:
                    self.end_chunked()
            except (BrokenPipeError, ConnectionResetError, socket.timeout, subprocess.TimeoutExpired):
                pass
            finally:
                kill_proc_tree(proc)

    def handle_video(self, q1):
        vid = q1("id").strip()
        if not VID_RE.match(vid):
            self.send_json(400, {"error": "bad id"})
            return
        ffmpeg = find_bin("ffmpeg")
        if not ffmpeg:
            self.send_json(503, {"error": "ffmpeg not installed on relay"})
            return
        q = q1("q", "edge").lower()
        start = max(0, int(q1("start", "0") or 0))
        if q == "wifi":
            vw, vh, fps, fps_x10, qv, abr = 240, 135, "8", 80, "10", "48k"
        else:
            vw, vh, fps, fps_x10, qv, abr = 160, 90, "2.5", 25, "15", "16k"

        audio_url, video_url, dur_s = resolve_media_urls(vid, need_video=True)

        with STREAM_SEM:
            acmd = [ffmpeg] + ffmpeg_input_args(audio_url, start) + [
                "-vn", "-ac", "1", "-ar", "22050", "-b:a", abr,
                "-flush_packets", "1", "-f", "mp3", "pipe:1",
            ]
            vcmd = [ffmpeg] + ffmpeg_input_args(video_url, start) + [
                "-an",
                "-vf", f"fps={fps},scale={vw}:{vh}:force_original_aspect_ratio=decrease",
                "-q:v", qv, "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1",
            ]
            aproc = subprocess.Popen(acmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
            vproc = subprocess.Popen(vcmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
            aq = queue.Queue(maxsize=12)
            vq = queue.Queue(maxsize=12)
            stop_ev = threading.Event()

            def put_q(qu, item):
                while not stop_ev.is_set():
                    try:
                        qu.put(item, timeout=0.5)
                        return
                    except queue.Full:
                        pass

            def read_audio():
                pts = start * 1000
                bytes_per_sec = 6000 if q == "wifi" else 2000
                try:
                    while not stop_ev.is_set():
                        data = aproc.stdout.read(2048)
                        if not data:
                            break
                        put_q(aq, (1, int(pts), data))
                        pts += len(data) * 1000 / bytes_per_sec
                finally:
                    put_q(aq, None)

            def read_video():
                buf = bytearray()
                frame_idx = 0
                step_ms = 10000.0 / fps_x10
                try:
                    while not stop_ev.is_set():
                        chunk = vproc.stdout.read(4096)
                        if not chunk:
                            break
                        buf.extend(chunk)
                        while True:
                            soi = buf.find(b"\xff\xd8")
                            if soi < 0:
                                buf.clear()
                                break
                            if soi > 0:
                                del buf[:soi]
                            eoi = buf.find(b"\xff\xd9", 2)
                            if eoi < 0:
                                break
                            jpeg = bytes(buf[:eoi + 2])
                            del buf[:eoi + 2]
                            pts = int(start * 1000 + frame_idx * step_ms)
                            frame_idx += 1
                            put_q(vq, (2, pts, jpeg))
                finally:
                    put_q(vq, None)

            threading.Thread(target=read_audio, daemon=True).start()
            threading.Thread(target=read_video, daemon=True).start()

            try:
                # Wait for first audio + first video before sending header so errors stay clean
                next_a = aq.get(timeout=25)
                next_v = vq.get(timeout=25)
                if next_a is None and next_v is None:
                    self.send_json(502, {"error": "Video transcode produced no data"})
                    return
                self.start_chunked("application/octet-stream")
                self.write_chunk(struct.pack("<4sHHHHI", b"WYT1", vw, vh, fps_x10, 22050, dur_s))
                # PTS-ordered merge: always emit whichever stream has the earlier PTS!
                while next_a is not None or next_v is not None:
                    if next_v is None or (next_a is not None and next_a[1] <= next_v[1]):
                        kind, pts, payload = next_a
                        next_a = aq.get(timeout=25)
                    else:
                        kind, pts, payload = next_v
                        next_v = vq.get(timeout=25)
                    hdr = struct.pack("<BII", kind, pts & 0xFFFFFFFF, len(payload))
                    self.write_chunk(hdr + payload)
                # both encoders must have finished cleanly for this to be the end
                if aproc.wait(timeout=10) == 0 and vproc.wait(timeout=10) == 0:
                    self.write_chunk(struct.pack("<BII", 3, 0, 0))
                    self.end_chunked()
            except (BrokenPipeError, ConnectionResetError, socket.timeout, queue.Empty, subprocess.TimeoutExpired):
                pass
            finally:
                stop_ev.set()
                kill_proc_tree(aproc)
                kill_proc_tree(vproc)


def main():
    global COOKIES_PATH, UPSTREAM_URL, YT_DLP_BIN, FFMPEG_BIN
    ap = argparse.ArgumentParser(description="WeaverOS YouTube Relay")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8790)
    ap.add_argument("--cookies", default=None, help="Path to Netscape cookies.txt for yt-dlp")
    ap.add_argument("--upstream", default=None, help="Upstream residential yt-relay URL for /audio and /video")
    ap.add_argument("--yt-dlp", dest="yt_dlp", default=None)
    ap.add_argument("--ffmpeg", default=None)
    args = ap.parse_args()
    COOKIES_PATH = args.cookies
    UPSTREAM_URL = args.upstream.rstrip("/") if args.upstream else None
    YT_DLP_BIN = args.yt_dlp
    FFMPEG_BIN = args.ffmpeg
    srv = StableServer((args.host, args.port), Handler)
    sys.stderr.write(
        f"[yt-relay] listening on http://{args.host}:{args.port} "
        f"(yt-dlp={find_bin('yt-dlp')}, ffmpeg={find_bin('ffmpeg')}, "
        f"cookies={bool(cookies_file())}, upstream={UPSTREAM_URL})\n"
    )
    sys.stderr.flush()
    srv.serve_forever()


if __name__ == "__main__":
    main()
