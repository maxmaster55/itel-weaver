"""Offline tests for the hub: python3 -m unittest test_hub (run in this folder)."""

import os
import re
import tempfile
import threading
import unittest
import urllib.error
import urllib.parse
import urllib.request

os.environ.setdefault("APP_PASSWORD", "pw")
os.environ["DATA_DIR"] = tempfile.mkdtemp()

import json  # noqa: E402
import time  # noqa: E402

import app  # noqa: E402
import shutil  # noqa: E402
import ytube  # noqa: E402

ytube_ok = ytube.available()
app.time_sleep_real = time.sleep
import tools  # noqa: E402
import web  # noqa: E402

PAGE = """<html><head><title> Test  page </title><style>.x{}</style>
<script>alert(1)</script></head><body>
<nav><a href="/home">Home</a> <a href="javascript:void(0)">JS</a></nav>
<h1>Big <a href="/h">news</a></h1>
<p>First para with <b>bold</b> and a <a href="https://example.org/x?a=1&amp;b=2">link</a>.</p>
<ul><li>one</li><li>two</li></ul>
<img src=a.png alt="A cat">
<form action="/search" method="get"><input type=hidden name=lang value=en>
<input type=text name=q><input type=submit></form>
<form action="/login" method="post"><input name=user></form>
<pre>line1
line2</pre>
<a href="https://duckduckgo.com/l/?uddg=https%3A%2F%2Ftarget.example%2Fp&rut=x">Result</a>
</body></html>"""


class Simplify(unittest.TestCase):
    def test_page(self):
        d = web.simplify("https://site.example/dir/page", PAGE)
        self.assertEqual(d["title"], "Test page")
        body = d["pages"][0]
        self.assertNotIn("alert", body)
        self.assertNotIn(".x{}", body)
        self.assertRegex(body, r"<b>Big \x00L\d+\x00news\x00E\x00</b>")
        self.assertIn("- one", body)
        self.assertIn("[A cat]", body)
        self.assertIn("line1<br>line2", body)
        self.assertIn("https://site.example/home", d["links"])
        self.assertIn("https://example.org/x?a=1&b=2", d["links"])
        self.assertIn("https://target.example/p", d["links"])
        self.assertEqual(len(d["forms"]), 1)  # the POST form is dropped
        self.assertEqual(d["forms"][0]["action"], "https://site.example/search")

    def test_pages_split(self):
        big = "<p>" + ("word " * 5000) + "</p>" + "<p>end</p>"
        d = web.simplify("https://a.example/", big)
        self.assertGreater(len(d["pages"]), 3)
        self.assertTrue(all(len(p) < web.PAGE_CHARS * 2 for p in d["pages"]))
        self.assertIn("end", d["pages"][-1])

    def test_broken_html(self):
        d = web.simplify("https://a.example/", "<p><a href=/x>never closed <b>text")
        self.assertTrue(d["pages"][0])
        self.assertEqual(d["links"], ["https://a.example/x"])

    def test_heading_links(self):
        d = web.simplify("http://x/", '<h2><a href="/a">Story one</a></h2><p>after</p>')
        self.assertEqual(d["links"], ["http://x/a"])
        self.assertIn("<b>\x00L1\x00Story one\x00E\x00</b>", d["pages"][0])

    def test_unclosed_head_and_title(self):
        for src in ("<html><head><title>T</title><body><p>Hello body</p>",
                    "<title>T<p>Hello body</p>"):
            self.assertIn("Hello body", web.simplify("http://x/", src)["pages"][0], src)

    def test_nested_a(self):
        d = web.simplify("http://x/", "<a href=/1>one <a href=/2>two</a> <p>other text</p>")
        self.assertEqual(d["links"], ["http://x/1", "http://x/2"])
        self.assertIn("other text", re.sub(r"\x00L\d+\x00.*?\x00E\x00", "", d["pages"][0]))

    def test_nul_markers_cannot_be_forged(self):
        d = web.simplify("http://x/", "<p>hi \x00L99\x00 there \x00F0\x00</p>")
        self.assertNotIn("\x00", d["pages"][0])
        d = web.simplify("http://x/", "a\x00L9\x00b", "text/plain")
        self.assertNotIn("\x00", d["pages"][0])

    def test_plain_split_keeps_entities(self):
        d = web.simplify("http://x/", "&" * 4000 + " " + "a" * 3499 + "\n\n\n" + "z", "text/plain")
        for p in d["pages"]:
            self.assertFalse(p.endswith("&am") or p.startswith("p;") or p.endswith("<"), p[-10:])
        self.assertIn("z", d["pages"][-1])

    def test_bold_closed_across_pages(self):
        d = web.simplify("http://x/", "<h1>" + "word " * 3000 + "</h1><p>tail</p>")
        for p in d["pages"]:
            self.assertEqual(p.count("<b>"), p.count("</b>"), p[:40])

    def test_gzip_bomb(self):
        import gzip as gz
        bomb = gz.compress(b"a" * (13 * 1024 * 1024))
        with self.assertRaises(web.FetchError):
            web._inflate(bomb, "gzip", 4 * web.MAX_BYTES)
        self.assertEqual(web._inflate(gz.compress(b"hello"), "gzip", 100), b"hello")
        import zlib
        self.assertEqual(web._inflate(zlib.compress(b"hi"), "deflate", 100), b"hi")
        raw = zlib.compressobj(wbits=-15)
        self.assertEqual(web._inflate(raw.compress(b"yo") + raw.flush(), "deflate", 100), b"yo")

    def test_ip_ranges(self):
        for ip in ("100.100.100.200", "fec0::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1",
                   "2002:7f00:1::", "192.168.1.1", "::1", "0.0.0.0", "224.0.0.1"):
            with self.assertRaises(web.FetchError, msg=ip):
                web._check_ip(ip)
        web._check_ip("8.8.8.8")
        web._check_ip("2606:4700::1111")

    def test_quote_url(self):
        self.assertEqual(web.quote_url("https://ar.wikipedia.org/wiki/مصر"),
                         "https://ar.wikipedia.org/wiki/%D9%85%D8%B5%D8%B1")
        self.assertEqual(web.quote_url("http://x.org/a b?q=1 2"), "http://x.org/a%20b?q=1%202")
        self.assertEqual(web.quote_url("http://x.org/a%20b?x=%41"), "http://x.org/a%20b?x=%41")

    def test_normalize(self):
        self.assertEqual(web.normalize("bbc.com"), "https://bbc.com")
        self.assertEqual(web.normalize("http://x.org/a"), "http://x.org/a")
        self.assertIsNone(web.normalize("weather in cairo"))
        self.assertIsNone(web.normalize("hello"))

    def test_blocks_private(self):
        for u in ("http://127.0.0.1/", "http://localhost:8000/", "http://169.254.169.254/",
                  "http://10.0.0.1/", "file:///etc/passwd", "ftp://x.org/"):
            with self.assertRaises(web.FetchError, msg=u):
                web.check_url(u)


class Tools(unittest.TestCase):
    def test_calc(self):
        c = tools.calc
        self.assertEqual(c("2+3*4"), "14")
        self.assertEqual(c("12x3"), "36")
        self.assertEqual(c("10/4"), "2.5")
        self.assertEqual(c("2^10"), "1024")
        self.assertEqual(c("50%"), "0.5")
        self.assertEqual(c("10 % 3"), "1")
        self.assertEqual(c("sqrt(16)"), "4")
        self.assertEqual(c("exp(0)"), "1")
        self.assertEqual(c("1,5*2"), "3")
        for bad in ("", "__import__('os')", "1/0", "9**9**9", "a+1", "2^1000000",
                    "(-8)^0.5", "sqrt((-8)^0.5)"):
            with self.assertRaises(tools.CalcError, msg=bad):
                c(bad)

    def test_convert(self):
        self.assertEqual(tools.convert("1", "km", "m"), "1 km = 1,000 m")
        self.assertEqual(tools.convert("100", "C", "F"), "100 C = 212 F")
        self.assertEqual(tools.convert("1", "GiB", "MiB"), "1 GiB = 1,024 MiB")
        with self.assertRaises(tools.CalcError):
            tools.convert("1", "km", "kg")
        with self.assertRaises(tools.CalcError):
            tools.convert("abc", "km", "m")

    def test_currency_offline(self):
        tools._fx.update(t=1e18, rates={"USD": 1, "EGP": 50, "EUR": 0.9})
        self.assertEqual(tools.convert("2", "usd", "egp"), "2 USD = 100 EGP")
        with self.assertRaises(tools.CalcError):
            tools.convert("2", "USD", "XXX")

    def test_feed(self):
        rss = b"""<?xml version="1.0"?><rss><channel><item><title>A</title>
        <link>https://n.example/a</link><description>&lt;p&gt;Hi &amp;amp; bye&lt;/p&gt;</description>
        </item></channel></rss>"""
        atom = b"""<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>B</title>
        <link rel="alternate" href="https://n.example/b"/><summary>S</summary></entry></feed>"""
        old = tools.get
        try:
            tools.get = lambda u: rss if "rss" in u else atom
            self.assertEqual(tools.feed("https://x/rss"), [("A", "https://n.example/a", "Hi & bye")])
            self.assertEqual(tools.feed("https://x/atom"), [("B", "https://n.example/b", "S")])
        finally:
            tools.get = old


@unittest.skipUnless(ytube_ok, "yt-dlp / imageio-ffmpeg not installed")
class YouTube(unittest.TestCase):
    """Runs the conversion on a generated clip, with yt-dlp's download faked."""

    def setUp(self):
        import subprocess
        self.tmp = tempfile.mkdtemp()
        ytube.CACHE = os.path.join(self.tmp, "cache")
        self.src = os.path.join(self.tmp, "clip.mp4")
        subprocess.run([ytube.ffmpeg(), "-loglevel", "error", "-f", "lavfi", "-i",
                        "testsrc=size=640x360:rate=30:duration=3", "-f", "lavfi", "-i",
                        "sine=frequency=440:duration=3", "-c:v", "libx264", "-pix_fmt",
                        "yuv420p", "-c:a", "aac", "-shortest", self.src], check=True)
        src = self.src

        class FakeYDL:
            def __init__(self, opts):
                self.opts = opts

            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

            def extract_info(self, url, download=False):
                if download:
                    shutil.copy(src, self.opts["outtmpl"].replace("%(ext)s", "mp4"))
                return {"duration": 3, "title": "Test"}
        import yt_dlp
        self._old = yt_dlp.YoutubeDL
        yt_dlp.YoutubeDL = FakeYDL

    def tearDown(self):
        import yt_dlp
        yt_dlp.YoutubeDL = self._old

    def probe(self, f):
        import subprocess
        r = subprocess.run([ytube.ffmpeg(), "-hide_banner", "-i", f], capture_output=True)
        return r.stderr.decode()

    def test_video_and_audio(self):
        vid = "abcdefghijk"
        for kind in ("v", "a", "o"):
            ytube.start(vid, kind, "Test")
            for _ in range(600):
                st, msg = ytube.status(vid, kind)
                if st in ("done", "error"):
                    break
                time.sleep(0.05)
            self.assertEqual(st, "done", msg)
        info = self.probe(ytube.path(vid, "v"))
        self.assertIn("mpeg4", info)
        self.assertRegex(info, r"240x13[56]")
        self.assertIn("aac", info)
        self.assertIn("mp3", self.probe(ytube.path(vid, "a")))

    def test_audio_only_source_fails_for_video(self):
        import subprocess
        import yt_dlp
        aud = os.path.join(self.tmp, "a.m4a")
        subprocess.run([ytube.ffmpeg(), "-loglevel", "error", "-f", "lavfi", "-i",
                        "sine=duration=2", "-c:a", "aac", aud], check=True)
        cls = yt_dlp.YoutubeDL

        class AudioYDL(cls):
            def extract_info(self, url, download=False):
                if download:
                    shutil.copy(aud, self.opts["outtmpl"].replace("%(ext)s", "mp4"))
                return {"duration": 2}
        yt_dlp.YoutubeDL = AudioYDL
        vid = "audioonly01"
        ytube.start(vid, "v")
        for _ in range(400):
            st, msg = ytube.status(vid, "v")
            if st in ("done", "error"):
                break
            time.sleep(0.05)
        self.assertEqual(st, "error")

    def test_stale_done_and_retry_redirect(self):
        vid = "staledone01"
        with ytube._lock:
            ytube.JOBS[(vid, "a")] = {"state": "done", "t": time.time()}
        self.assertEqual(ytube.status(vid, "a"), (None, None))
        self.assertFalse(ytube.ID_RE.match("abcdefghijk\n"))
        srv = app.ThreadingHTTPServer(("127.0.0.1", 0), app.Handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            with ytube._lock:
                ytube.JOBS[(vid, "a")] = {"state": "error", "t": time.time(), "err": "x"}
            base = f"http://127.0.0.1:{srv.server_address[1]}"

            class NoRedirect(urllib.request.HTTPRedirectHandler):
                def redirect_request(self, *a, **k):
                    return None
            op = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect)
            try:
                op.open(f"{base}/yt/get?s={app.token()}&id={vid}&k=a&retry=1")
                self.fail("expected a redirect")
            except urllib.error.HTTPError as e:
                self.assertEqual(e.code, 302)
                self.assertNotIn("retry", e.headers["Location"])
        finally:
            srv.shutdown()

    def test_file_route_and_range(self):
        os.makedirs(ytube.CACHE, exist_ok=True)
        with open(ytube.path("zzzzzzzzzzz", "a"), "wb") as f:
            f.write(b"0123456789")
        srv = app.ThreadingHTTPServer(("127.0.0.1", 0), app.Handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{srv.server_address[1]}/yt/f/zzzzzzzzzzz-a.mp3?s={app.token()}"
            op = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with op.open(url) as r:
                self.assertEqual(r.read(), b"0123456789")
                self.assertEqual(r.headers["Content-Type"], "audio/mpeg")
            req = urllib.request.Request(url, headers={"Range": "bytes=2-4"})
            with op.open(req) as r:
                self.assertEqual(r.status, 206)
                self.assertEqual(r.read(), b"234")
        finally:
            srv.shutdown()


class Requests(unittest.TestCase):
    def test_request_becomes_issue(self):
        calls = []

        def fake(method, path, body=None):
            calls.append((method, path, body))
            if method == "POST":
                return {"number": 42, "html_url": "https://github.com/o/r/issues/42"}
            return [{"number": 42, "state": "closed", "comments": 1}]
        old = (app._github, app.GITHUB_TOKEN, app.FEATURE_REPO)
        app._github, app.GITHUB_TOKEN, app.FEATURE_REPO = fake, "t", "o/r"
        app._req_sync["t"] = 0
        try:
            with app.LOCK:
                r = {"id": app.new_id(), "t": time.time(), "text": "Add a radio\nwith presets"}
                app.STATE["requests"].append(r)
            self.assertEqual(app.send_request(r), "")
            m, path, body = calls[0]
            self.assertEqual((m, path), ("POST", "/repos/o/r/issues"))
            self.assertEqual(body["title"], "Add a radio")
            self.assertEqual(body["labels"], ["phone-request"])
            html_out = app.requests_page().decode()
            self.assertIn("#42 done, 1 reply", html_out)
        finally:
            app._github, app.GITHUB_TOKEN, app.FEATURE_REPO = old

    def test_not_configured(self):
        r = {"id": 1, "t": time.time(), "text": "x"}
        self.assertIn("Not sent", app.send_request(r))


class Gist(unittest.TestCase):
    def test_no_overwrite_before_read(self):
        calls = []
        saved = {"notes": [{"id": 7, "t": 1, "text": "old"}], "next_id": 8}
        state = {"fail": True}

        def fake(method, body=None):
            calls.append(method)
            if method == "GET":
                if state["fail"]:
                    raise OSError("offline")
                return {"files": {"hub.json": {"content": json.dumps(saved)}}}
            return {}
        old = (app._gist, app.time.sleep)
        app._gist, app.time.sleep = fake, lambda s: None
        try:
            app._gist_ok.clear()
            with app.LOCK:
                app.STATE["notes"] = [{"id": 1, "t": 2, "text": "new"}]
            app._gist_dirty.set()
            t = threading.Thread(target=app._gist_writer, daemon=True)
            t.start()
            for _ in range(200):
                if calls.count("GET") >= 2:
                    break
                app.time_sleep_real(0.005)
            self.assertNotIn("PATCH", calls)
            state["fail"] = False
            for _ in range(400):
                if "PATCH" in calls:
                    break
                app.time_sleep_real(0.005)
            self.assertIn("PATCH", calls)
            texts = [n["text"] for n in app.STATE["notes"]]
            self.assertEqual(texts, ["old", "new"])
            self.assertGreater(app.STATE["next_id"], 7)
        finally:
            app._gist, app.time.sleep = old
            app._gist_ok.clear()
            app._gist_dirty.clear()


class Server(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        app.load()
        cls.srv = app.ThreadingHTTPServer(("127.0.0.1", 0), app.Handler)
        cls.base = f"http://127.0.0.1:{cls.srv.server_address[1]}"
        threading.Thread(target=cls.srv.serve_forever, daemon=True).start()
        cls.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    @classmethod
    def tearDownClass(cls):
        cls.srv.shutdown()

    def get(self, path, data=None):
        body = urllib.parse.urlencode(data).encode() if data is not None else None
        try:
            with self.opener.open(self.base + path, body, timeout=5) as r:
                return r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def post_bytes(self, path, data, ctype):
        req = urllib.request.Request(self.base + path, data=data, headers={"Content-Type": ctype})
        try:
            with self.opener.open(req, timeout=5) as r:
                return r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    def test_dictate(self):
        tok = app.token()
        audio = b"#!AMR\n" + bytes(500)
        s, body = self.post_bytes("/api/dictate?s=wrong", audio, "audio/amr")
        self.assertEqual(s, 401)
        s, body = self.post_bytes(f"/api/dictate?s={tok}", b"", "audio/amr")
        self.assertEqual(s, 400)
        old_key = {k: os.environ.pop(k, None) for k in ("STT_API_KEY", "OPENAI_API_KEY")}
        try:
            s, body = self.post_bytes(f"/api/dictate?s={tok}", audio, "audio/amr")
            self.assertEqual(s, 503)
            self.assertIn("not set up", json.loads(body)["error"])
        finally:
            for k, v in old_key.items():
                if v is not None:
                    os.environ[k] = v
        seen = []
        real = app.transcribe
        app.transcribe = lambda a: (seen.append(a) or "a shopping list", "")
        try:
            s, body = self.post_bytes(f"/api/dictate?s={tok}", audio, "audio/amr")
        finally:
            app.transcribe = real
        self.assertEqual((s, json.loads(body)), (200, {"text": "a shopping list"}))
        self.assertEqual(seen, [audio])

    def test_login_and_pages(self):
        s, body = self.get("/")
        self.assertIn("Password", body)
        s, body = self.get("/login", {"p": "wrong"})
        self.assertIn("Wrong password", body)
        s, body = self.get("/login", {"p": "pw"})
        self.assertIn("itel hub", body)
        tok = app.token()
        for path in ("/chat", "/web", "/notes", "/todo", "/calc", "/conv", "/weather", "/news"):
            s, body = self.get(f"{path}?s={tok}")
            self.assertEqual(s, 200, path)
            self.assertIn("0 Home", body, path)
        s, body = self.get("/notes?s=bad")
        self.assertIn("Password", body)

    def test_notes_todo_roundtrip(self):
        tok = app.token()
        self.get("/notes/add", {"s": tok, "t": "<script>x</script>"})
        s, body = self.get(f"/notes?s={tok}")
        self.assertIn("&lt;script&gt;x&lt;/script&gt;", body)
        self.get("/todo/add", {"s": tok, "t": "milk"})
        tid = app.STATE["todos"][-1]["id"]
        self.get(f"/todo/toggle?s={tok}&id={tid}")
        self.assertTrue(app.STATE["todos"][-1]["done"])
        self.get(f"/todo/clear?s={tok}")
        self.assertFalse(any(t["id"] == tid for t in app.STATE["todos"]))

    def test_web_view_from_cache(self):
        tok = app.token()
        url = "https://cached.example/"
        doc = web.simplify(url, PAGE)
        doc["url"] = url
        app.WEB_CACHE[url] = (1e18, doc)
        s, body = self.get(f"/web/view?s={tok}&u={urllib.parse.quote(url)}")
        self.assertIn(">news</a></b>", body)
        self.assertIn("/web/view?s=", body)
        self.assertNotIn("\x00", body)
        self.assertIn('name="f_q"', body)
        s, body = self.get(f"/web/form?s={tok}&_a={urllib.parse.quote('https://cached.example/search')}"
                           "&f_q=hi+there&f_lang=en")
        # redirected to a view of the search URL; the fetch fails offline, which is fine
        self.assertEqual(s, 200)

    def test_bad_web_address(self):
        tok = app.token()
        s, body = self.get(f"/web/view?s={tok}&u=http://127.0.0.1:1/")
        self.assertIn("not allowed", body)


if __name__ == "__main__":
    unittest.main()
