#!/usr/bin/env python3
"""Tests for ota-publish.py / ota-relay.py against an in-process fake devlink.

The fake maps /sdcard into a temp dir and really runs the shell commands with /bin/sh
(sha256sum, gunzip, dd, cat, mv ...). Run: python3 scripts/test-ota-relay.py
"""

import hashlib
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
import warnings
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import otalib  # noqa: E402

warnings.simplefilter("ignore", ResourceWarning)
TOKEN = "test-token"


class FakePhone:
    def __init__(self):
        self.tmp = tempfile.mkdtemp(prefix="fakephone-")
        self.root = os.path.join(self.tmp, "sdcard")
        os.makedirs(os.path.join(self.root, ".weaveros", "ota"))
        self.call = {"state": "idle", "calls": []}
        self.puts = []          # successful PUT paths, in order
        self.shells = []
        self.drop_puts_after = None  # drop (hang up on) PUTs once this many succeeded
        fake = self

        class H(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def reply(self, code, obj):
                b = json.dumps(obj).encode()
                self.send_response(code)
                self.send_header("Content-Length", str(len(b)))
                self.end_headers()
                self.wfile.write(b)

            def authed(self):
                if self.headers.get("X-Token") != TOKEN:
                    self.reply(401, {"error": "token"})
                    return False
                return True

            def do_GET(self):
                u = urlparse(self.path)
                if u.path == "/":
                    return self.reply(200, {"devlink": 1})
                if not self.authed():
                    return
                if u.path == "/call":
                    return self.reply(200, fake.call)
                self.reply(404, {"error": "nope"})

            def do_POST(self):
                body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                if not self.authed():
                    return
                cmd = body.decode().replace("/sdcard", fake.root)
                fake.shells.append(cmd)
                p = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True, timeout=120)
                self.reply(200, {"exit": p.returncode, "timed_out": False, "ms": 1, "cut": False,
                                 "stdout": p.stdout.replace(fake.root, "/sdcard"),
                                 "stderr": p.stderr.replace(fake.root, "/sdcard")})

            def do_PUT(self):
                body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
                if not self.authed():
                    return
                path = parse_qs(urlparse(self.path).query)["path"][0]
                if path.startswith("/sdcard/.weaveros") or len(body) > 4 << 20:
                    return self.reply(403, {"error": "refused"})
                if fake.drop_puts_after is not None and len(fake.puts) >= fake.drop_puts_after:
                    self.connection.close()
                    return
                real = path.replace("/sdcard", fake.root, 1)
                os.makedirs(os.path.dirname(real), exist_ok=True)
                with open(real + ".part", "wb") as f:
                    f.write(body)
                os.rename(real + ".part", real)
                fake.puts.append(path)
                self.reply(200, {"path": path, "bytes": len(body)})

        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.url = f"http://127.0.0.1:{self.srv.server_address[1]}"
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def close(self):
        self.srv.shutdown()
        shutil.rmtree(self.tmp, ignore_errors=True)

    def path(self, p):
        return p.replace("/sdcard", self.root, 1)

    def write(self, p, data):
        real = self.path(p)
        os.makedirs(os.path.dirname(real), exist_ok=True)
        with open(real, "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())

    def read(self, p):
        try:
            with open(self.path(p), "rb") as f:
                return f.read()
        except FileNotFoundError:
            return None

    def sha(self, p):
        d = self.read(p)
        return hashlib.sha256(d).hexdigest() if d is not None else None


def make_image(seed, patch_seed=None):
    """18350080 bytes, DHTB header, mostly zero, ~700 KB of random data (so the gz is several chunks)."""
    r = random.Random(seed)
    b = bytearray(otalib.IMAGE_SIZE)
    b[:4] = b"DHTB"
    b[1 << 20:(1 << 20) + 700_000] = r.randbytes(700_000)
    if patch_seed is not None:
        r = random.Random(patch_seed)
        for off in (5 << 20, 9 << 20, (9 << 20) + 8192):
            b[off:off + 4096] = r.randbytes(4096)
    return bytes(b)


def run_tool(script, *args):
    return subprocess.run([sys.executable, os.path.join(HERE, script), *args], capture_output=True, text=True, timeout=300)


class OtaTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.work = tempfile.mkdtemp(prefix="otatest-")
        w = cls.work
        cls.base_img = make_image(1)
        cls.new_img = make_image(1, patch_seed=2)
        cls.other_img = make_image(7)
        for n, d in (("base.bin", cls.base_img), ("new.bin", cls.new_img), ("other.bin", cls.other_img)):
            with open(os.path.join(w, n), "wb") as f:
                f.write(d)
        cls.apps = b"#!apps\n" + os.urandom(3000)
        with open(os.path.join(w, "apps"), "wb") as f:
            f.write(cls.apps)
        cls.root = os.path.join(w, "bundles")
        cls.publish("b1", 100)
        cls.token_file = os.path.join(w, "token")
        with open(cls.token_file, "w") as f:
            f.write(TOKEN + "\n")
        cls.new_sha = hashlib.sha256(cls.new_img).hexdigest()
        cls.base_sha = hashlib.sha256(cls.base_img).hexdigest()

    @classmethod
    def publish(cls, bid, seq, out=None):
        p = run_tool("ota-publish.py", "--id", bid, "--title", "Test " + bid, "--notes", "one;two;three",
                     "--image", os.path.join(cls.work, "new.bin"), "--base", os.path.join(cls.work, "base.bin"),
                     "--apps", os.path.join(cls.work, "apps"), "--seq", str(seq),
                     "--out", out or os.path.join(cls.root, bid))
        assert p.returncode == 0, p.stderr
        return p

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.work, ignore_errors=True)

    def setUp(self):
        self.ph = FakePhone()
        self.addCleanup(self.ph.close)
        self.ph.write(otalib.IMAGE_INSTALLED, self.base_img)
        self.ph.write(otalib.COMPONENTS["apps"][0], b"old apps")

    def relay(self, *extra):
        return run_tool("ota-relay.py", "--bundle-root", self.root, "--token-file", self.token_file,
                        "--base", self.ph.url, "--once", "--backoff-base", "0.01", "--fail-base", "0.01",
                        "--link-wait", "5", *extra)

    def pending(self):
        t = self.ph.read(otalib.PENDING_CONF)
        return otalib.parse_conf(t.decode()) if t else None

    def assert_staged(self):
        conf = self.pending()
        self.assertIsNotNone(conf)
        self.assertEqual(conf["id"], "b1")
        self.assertEqual(conf["notes"], "one;two;three")
        self.assertEqual(conf["image"], otalib.IMAGE_PENDING)
        self.assertEqual(conf["sha256"], self.new_sha)
        self.assertEqual(self.ph.sha(otalib.IMAGE_PENDING), self.new_sha)
        self.assertEqual(conf["apps_stage"], otalib.COMPONENTS["apps"][1])
        self.assertEqual(self.ph.read(conf["apps_stage"]), self.apps)
        self.assertEqual(conf["apps_sha256"], hashlib.sha256(self.apps).hexdigest())
        self.assertFalse(any(n.startswith("ota-stage-") for n in os.listdir(self.ph.root)), "stage dir left behind")

    def test_publish_bundle(self):
        j = json.load(open(os.path.join(self.root, "b1", "bundle.json")))
        self.assertEqual(j["id"], "b1")
        self.assertEqual(j["image"]["size"], otalib.IMAGE_SIZE)
        self.assertEqual(j["image"]["sha256"], self.new_sha)
        self.assertEqual(j["deltas"][0]["base_sha256"], self.base_sha)
        self.assertEqual(j["deltas"][0]["target_sha256"], self.new_sha)
        self.assertEqual([p["offset"] for p in j["deltas"][0]["patches"]], [5 << 20, 9 << 20])
        self.assertIn("apps", j["components"])
        # deterministic
        other = os.path.join(self.work, "again")
        self.publish("b1", 100, out=other)
        for f in ("user-linux.bin.gz", "apps.gz", "bundle.json"):
            self.assertEqual(open(os.path.join(other, f), "rb").read(), open(os.path.join(self.root, "b1", f), "rb").read(), f)
        bad = os.path.join(self.work, "short.bin")
        open(bad, "wb").write(b"DHTB" + b"\0" * 10)
        p = run_tool("ota-publish.py", "--id", "x", "--title", "t", "--image", bad, "--out", os.path.join(self.work, "x"))
        self.assertNotEqual(p.returncode, 0)

    def test_delta_stage(self):
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("image: delta", p.stdout)
        self.assert_staged()
        self.assertFalse(any("user-linux.bin.gz" in x for x in self.ph.puts), "full image was uploaded")

    def test_unknown_base_full_image(self):
        self.ph.write(otalib.IMAGE_INSTALLED, self.other_img)
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("image: full", p.stdout)
        self.assert_staged()
        self.assertTrue(any("user-linux.bin.gz" in x or "/c/" in x for x in self.ph.puts))

    def test_resume_after_interruption(self):
        self.ph.write(otalib.IMAGE_INSTALLED, self.other_img)
        self.ph.drop_puts_after = 3
        p = self.relay("--retries", "1")
        self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
        self.assertIsNone(self.pending())
        done = list(self.ph.puts)
        self.assertEqual(len(done), 3)
        self.ph.drop_puts_after = None
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assert_staged()
        self.assertEqual(len(self.ph.puts), len(set(self.ph.puts)), "a finished chunk was re-sent")
        self.assertTrue(set(done) <= set(self.ph.puts))

    def test_bad_id_not_staged(self):
        self.ph.write(otalib.BAD_IDS, "zzz\nb1\n")
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIsNone(self.pending())
        self.assertEqual(self.ph.puts, [])

    def test_no_staging_during_call(self):
        self.ph.call = {"state": "active", "calls": [{"idx": 1}]}
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("call active", p.stdout)
        self.assertIsNone(self.pending())
        self.assertEqual(self.ph.puts, [])
        self.assertEqual(self.ph.shells, [])

    def test_second_run_is_noop(self):
        self.assertEqual(self.relay().returncode, 0)
        self.assert_staged()
        puts, conf = len(self.ph.puts), self.ph.read(otalib.PENDING_CONF)
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn("already pending", p.stdout)
        self.assertEqual(len(self.ph.puts), puts)
        self.assertEqual(self.ph.read(otalib.PENDING_CONF), conf)

    def test_newest_seq_wins_and_stale_stage_cleaned(self):
        self.publish("b2", 200)
        self.ph.write("/sdcard/ota-stage-old/junk", "x")
        p = self.relay()
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(self.pending()["id"], "b2")
        self.assertFalse(os.path.exists(self.ph.path("/sdcard/ota-stage-old")))
        shutil.rmtree(os.path.join(self.root, "b2"))


if __name__ == "__main__":
    unittest.main(verbosity=2, warnings="ignore")
