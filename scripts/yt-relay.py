#!/usr/bin/env python3
"""WeaverOS YouTube Relay (yt-relay): ultra-low-bandwidth proxy & transcoder.

Runs on the owner's relay host (bound to 127.0.0.1:8790 by default) and is
reached from the phone encrypted over its existing SSH tunnel via
`-L 127.0.0.1:8790:127.0.0.1:8790` in remote-link.sh (zero public ports!).

Endpoints:
  GET /health
  GET /search?q=<query>&n=15
  GET /info?id=<videoId>
  GET /thumb?id=<videoId>&w=72&h=42
  GET /audio?id=<videoId>&q=edge|wifi&start=<sec>   -> mono 22050 Hz MP3 stream
  GET /video?id=<videoId>&q=edge|wifi&start=<sec>   -> WYT1 interleaved MP3 + JPEG stream
"""

import argparse
import json
import os
import queue
import re
import shutil
import struct
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

INNERTUBE_UA = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
VID_RE = re.compile(r"^[A-Za-z0-9_-]{11}$")

# Simple in-memory caches (bounded)
THUMB_CACHE = {}
THUMB_LOCK = threading.Lock()
URL_CACHE = {}  # id -> (ts, audio_url, video_url, dur_s)
URL_LOCK = threading.Lock()
COOKIES_PATH = None


def cookies_file():
    for p in (
        COOKIES_PATH,
        os.environ.get("YT_COOKIES"),
        os.path.expanduser("~/.config/yt-relay/cookies.txt"),
    ):
        if p and os.path.isfile(p) and os.path.getsize(p) > 0:
            return p
    return None


def find_bin(name):
    for p in (
        shutil.which(name),
        os.path.expanduser(f"~/.local/bin/{name}"),
        f"/usr/local/bin/{name}",
        f"/usr/bin/{name}",
    ):
        if p and os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    return None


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
    # Fetch compact JSON with audio-only and low-res video stream URLs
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
    fmts = meta.get("formats") or []

    # Best small audio-only stream (low server bandwidth, clean decode)
    aud_cands = [f for f in fmts if f.get("url") and f.get("acodec") not in (None, "none") and f.get("vcodec") in (None, "none")]
    aud_cands.sort(key=lambda f: f.get("abr") or 999)
    audio_url = aud_cands[0]["url"] if aud_cands else None

    # Lowest-bandwidth video stream (144p..360p) for transcoding to 160x90 / 240x135
    vid_cands = [f for f in fmts if f.get("url") and f.get("vcodec") not in (None, "none") and (f.get("height") or 9999) <= 360]
    vid_cands.sort(key=lambda f: (f.get("height") or 9999, f.get("tbr") or 9999))
    video_url = vid_cands[0]["url"] if vid_cands else None

    # Fallback: combined muxed stream
    if not audio_url or (need_video and not video_url):
        mux = [f for f in fmts if f.get("url") and f.get("acodec") not in (None, "none") and f.get("vcodec") not in (None, "none")]
        mux.sort(key=lambda f: f.get("height") or 9999)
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


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write(f"[yt-relay] {self.address_string()} - {fmt % args}\n")

    def send_json(self, code, obj):
        body = json.dumps(obj, separators=(",", ":")).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        parsed = urllib.parse.urlsplit(self.path)
        qs = urllib.parse.parse_qs(parsed.query)
        q1 = lambda k, d="": (qs.get(k) or [d])[0]

        try:
            if parsed.path == "/health":
                self.send_json(200, {
                    "ok": True,
                    "yt_dlp": bool(find_bin("yt-dlp")),
                    "ffmpeg": bool(find_bin("ffmpeg")),
                    "cookies": bool(cookies_file()),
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

            if parsed.path == "/audio":
                self.handle_audio(q1)
                return

            if parsed.path == "/video":
                self.handle_video(q1)
                return

            self.send_json(404, {"error": "not found"})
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

        cmd = [ffmpeg, "-hide_banner", "-loglevel", "error"]
        if start > 0:
            cmd += ["-ss", str(start)]
        cmd += [
            "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5",
            "-i", audio_url,
            "-vn", "-ac", "1", "-ar", "22050", "-b:a", bitrate,
            "-f", "mp3", "pipe:1",
        ]
        proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        try:
            self.send_response(200)
            self.send_header("Content-Type", "audio/mpeg")
            self.send_header("Connection", "close")
            self.end_headers()
            while True:
                chunk = proc.stdout.read(2048)
                if not chunk:
                    break
                self.wfile.write(chunk)
                self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            try:
                proc.kill()
                proc.wait(timeout=2)
            except Exception:
                pass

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

        # Spawn audio MP3 pipeline and video MJPEG pipeline in parallel
        acmd = [ffmpeg, "-hide_banner", "-loglevel", "error"]
        vcmd = [ffmpeg, "-hide_banner", "-loglevel", "error"]
        if start > 0:
            acmd += ["-ss", str(start)]
            vcmd += ["-ss", str(start)]
        acmd += [
            "-reconnect", "1", "-reconnect_streamed", "1",
            "-i", audio_url, "-vn", "-ac", "1", "-ar", "22050", "-b:a", abr, "-f", "mp3", "pipe:1",
        ]
        vcmd += [
            "-reconnect", "1", "-reconnect_streamed", "1",
            "-i", video_url, "-an",
            "-vf", f"fps={fps},scale={vw}:{vh}:force_original_aspect_ratio=decrease",
            "-q:v", qv, "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1",
        ]
        aproc = subprocess.Popen(acmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        vproc = subprocess.Popen(vcmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        pkt_q = queue.Queue(maxsize=32)
        stop_ev = threading.Event()

        def read_audio():
            pts = start * 1000
            bytes_per_sec = 6000 if q == "wifi" else 2000
            try:
                while not stop_ev.is_set():
                    data = aproc.stdout.read(2048)
                    if not data:
                        break
                    pkt_q.put((1, int(pts), data))
                    pts += len(data) * 1000 / bytes_per_sec
            finally:
                pkt_q.put((0, 0, b""))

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
                        pkt_q.put((2, pts, jpeg))
            finally:
                pkt_q.put((0, 0, b""))

        ta = threading.Thread(target=read_audio, daemon=True)
        tv = threading.Thread(target=read_video, daemon=True)
        ta.start()
        tv.start()

        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Connection", "close")
            self.end_headers()
            # WYT1 16-byte header
            self.wfile.write(struct.pack("<4sHHHHI", b"WYT1", vw, vh, fps_x10, 22050, dur_s))
            self.wfile.flush()
            done_cnt = 0
            while done_cnt < 2:
                kind, pts, payload = pkt_q.get()
                if kind == 0:
                    done_cnt += 1
                    continue
                hdr = struct.pack("<BII", kind, pts & 0xFFFFFFFF, len(payload))
                self.wfile.write(hdr)
                self.wfile.write(payload)
                self.wfile.flush()
            self.wfile.write(struct.pack("<BII", 3, 0, 0))
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            stop_ev.set()
            for p in (aproc, vproc):
                try:
                    p.kill()
                    p.wait(timeout=2)
                except Exception:
                    pass


def main():
    global COOKIES_PATH
    ap = argparse.ArgumentParser(description="WeaverOS YouTube Relay")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8790)
    ap.add_argument("--cookies", default=None, help="Path to Netscape cookies.txt for yt-dlp")
    args = ap.parse_args()
    COOKIES_PATH = args.cookies
    srv = ThreadingHTTPServer((args.host, args.port), Handler)
    sys.stderr.write(
        f"[yt-relay] listening on http://{args.host}:{args.port} "
        f"(yt-dlp={bool(find_bin('yt-dlp'))}, ffmpeg={bool(find_bin('ffmpeg'))}, cookies={bool(cookies_file())})\n"
    )
    srv.serve_forever()


if __name__ == "__main__":
    main()
