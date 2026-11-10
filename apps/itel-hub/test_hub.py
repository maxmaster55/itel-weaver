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

import app  # noqa: E402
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
        self.assertIn("<b>Big news</b>", body)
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
        for bad in ("", "__import__('os')", "1/0", "9**9**9", "a+1", "2^1000000"):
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
        self.assertIn("Big news", body)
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
