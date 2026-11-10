"""App builder tests with a fake Claude (no network)."""

import json
import os
import threading
import time
import unittest
import urllib.error
import urllib.parse
import urllib.request

import builder

GOOD = '''```weave
// name: Hello
fn draw() {
  title("Hello")
  ctext(100, "Hi", "hot")
}
```'''
BAD = "```weave\nfn draw() {\n  title(x)\n}\n```"


class FakeAI:
    def __init__(self, replies):
        self.replies = list(replies)
        self.calls = []

    def __call__(self, system, messages):
        self.calls.append([dict(m) for m in messages])
        return self.replies.pop(0)


class Builder(unittest.TestCase):
    def test_good_first_time(self):
        ai = FakeAI([GOOD])
        r = builder.build("say hello", ai)
        self.assertTrue(r["ok"])
        self.assertEqual(r["name"], "Hello")
        self.assertEqual(r["tries"], 1)
        self.assertIn("Weave", ai.calls and builder.SYSTEM)

    def test_error_goes_back_to_claude(self):
        ai = FakeAI([BAD, GOOD])
        r = builder.build("say hello", ai)
        self.assertTrue(r["ok"])
        self.assertEqual(r["tries"], 2)
        fix = ai.calls[1][-1]["content"]
        self.assertIn("unknown variable x", fix)

    def test_gives_up(self):
        r = builder.build("x", FakeAI([BAD] * 4))
        self.assertFalse(r["ok"])
        self.assertIn("unknown variable x", r["problem"])

    def test_name_added_when_missing(self):
        r = builder.build("a counter app", FakeAI(["fn draw() { title(\"C\") }"]))
        self.assertTrue(r["ok"])
        self.assertEqual(r["name"], "A counter app")

    def test_change_includes_old_code(self):
        ai = FakeAI([GOOD])
        builder.build("make it red", ai, previous="fn draw() { }")
        self.assertIn("fn draw() { }", ai.calls[0][0]["content"])

    def test_slug(self):
        self.assertEqual(builder.slug("Tip Calc!"), "tip-calc")
        self.assertEqual(builder.slug(None), "app")


class Server(unittest.TestCase):
    """The /build pages end to end, with the AI replaced."""

    @classmethod
    def setUpClass(cls):
        import tempfile
        os.environ["APP_PASSWORD"] = "pw"
        os.environ["DATA_DIR"] = tempfile.mkdtemp()
        import importlib
        import app
        importlib.reload(app)
        cls.app = app
        app.ask_builder = FakeAI([GOOD] * 10)
        from http.server import ThreadingHTTPServer
        cls.srv = ThreadingHTTPServer(("127.0.0.1", 0), app.Handler)
        threading.Thread(target=cls.srv.serve_forever, daemon=True).start()
        cls.base = f"http://127.0.0.1:{cls.srv.server_port}"

    @classmethod
    def tearDownClass(cls):
        cls.srv.shutdown()

    def get(self, path, data=None):
        url = self.base + path + ("&" if "?" in path else "?") + "s=" + self.app.token()
        body = urllib.parse.urlencode(data).encode() if data is not None else None
        with urllib.request.urlopen(url, data=body) as r:
            return r.read().decode(), r.headers

    def test_build_flow(self):
        page, _ = self.get("/build")
        self.assertIn("Build an app", page)
        page, _ = self.get("/build/new", {"t": "say hello"})
        for _ in range(50):
            if "Download" in page:
                break
            time.sleep(0.05)
            ids = [a["id"] for a in self.app.STATE["apps"]]
            page, _ = self.get(f"/build/app?id={ids[-1]}")
        self.assertIn("Download hello.wapp", page)
        aid = self.app.STATE["apps"][-1]["id"]
        code, headers = self.get(f"/build/file?id={aid}")
        self.assertIn("// name: Hello", code)
        self.assertIn("hello.wapp", headers["Content-Disposition"])
        api, _ = self.get(f"/api/app?id={aid}")
        self.assertIn('"status": "ready"', api)

    def post_raw(self, path, data):
        req = urllib.request.Request(self.base + path, data=urllib.parse.urlencode(data).encode())
        try:
            with urllib.request.urlopen(req) as r:
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read())

    def test_phone_login_and_api(self):
        self.assertEqual(self.post_raw("/api/login", {"p": "nope"}), (401, {"error": "wrong password"}))
        status, got = self.post_raw("/api/login", {"p": "pw"})
        self.assertEqual((status, got["s"]), (200, self.app.token()))
        self.assertEqual(self.post_raw("/api/build", {"t": "x", "s": "bad"})[0], 401)
        status, got = self.post_raw("/api/build", {"t": "say hello", "s": self.app.token()})
        self.assertEqual(status, 200)
        self.assertIn("id", got)


if __name__ == "__main__":
    unittest.main()
