#!/usr/bin/env python3
"""Stage a verified WeaverOS OTA update onto the phone over devlink (USB or EDGE).

Never flashes without owner approval: stages verified artifacts into
`/sdcard/.weaveros/ota/` and writes `/sdcard/.weaveros/ota/pending.conf` so
WeaverOS shows the on-phone "Update ready — Update now / Later" prompt (and
keeps the update available in Settings > System update).

Supports resumable 128 KB chunks over EDGE, optional delta patching of
`user-linux.bin` from the phone's current `/sdcard/.weaveros/ota/user-linux.bin`,
and optional `wtui-apps`, `phoned`, and `mocord` payloads.
"""

import argparse
import hashlib
import json
import os
import sys
import time
import urllib.parse
import urllib.request

CHUNK = 131072
STAGE = "/sdcard/ota-stage-pending"


class Devlink:
    def __init__(self, base, token):
        self.base = base.rstrip("/")
        self.token = token

    def req(self, method, path, data=b"", timeout=90):
        r = urllib.request.Request(self.base + path, data=data if method in ("PUT", "POST") else None, method=method)
        r.add_header("X-Token", self.token)
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            return resp.status, resp.read()

    def wait_link(self):
        waited = 0
        while True:
            try:
                st, _ = self.req("GET", "/", timeout=10)
                if st == 200:
                    if waited:
                        print(f"  link back up after {waited}s", flush=True)
                    return
            except Exception:
                pass
            time.sleep(5)
            waited += 5

    def shell(self, cmd, timeout=90):
        for attempt in range(12):
            try:
                self.wait_link()
                _, body = self.req("POST", f"/shell?timeout={timeout}", cmd.encode(), timeout=timeout + 25)
                return json.loads(body.decode())
            except Exception as e:
                print(f"  shell retry {attempt + 1}: {e}", flush=True)
                time.sleep(5)
        raise RuntimeError(f"shell failed: {cmd}")

    def put_file(self, remote_path, data):
        q = urllib.parse.urlencode({"path": remote_path})
        for attempt in range(15):
            try:
                self.wait_link()
                st, body = self.req("PUT", f"/files?{q}", data, timeout=120)
                if st == 200:
                    return json.loads(body.decode())
            except Exception as e:
                print(f"  PUT {remote_path} retry {attempt + 1}: {e}", flush=True)
                time.sleep(5)
        raise RuntimeError(f"PUT failed: {remote_path}")

    def upload_chunked(self, local_path, remote_name):
        raw = open(local_path, "rb").read()
        want_sha = hashlib.sha256(raw).hexdigest()
        j = self.shell(f"sha256sum {STAGE}/{remote_name} 2>/dev/null || true")
        if want_sha in j.get("stdout", ""):
            print(f"ALREADY ON PHONE: {remote_name} ({want_sha[:12]})", flush=True)
            return want_sha
        j = self.shell(f"mkdir -p {STAGE}/c && sha256sum {STAGE}/c/{remote_name}.* 2>/dev/null || true")
        have = {}
        for line in j.get("stdout", "").splitlines():
            parts = line.split()
            if len(parts) == 2:
                have[os.path.basename(parts[1])] = parts[0]
        total = (len(raw) + CHUNK - 1) // CHUNK
        t0 = time.time()
        for idx in range(total):
            part = raw[idx * CHUNK : (idx + 1) * CHUNK]
            cname = f"{remote_name}.{idx:03d}"
            csha = hashlib.sha256(part).hexdigest()
            if have.get(cname) == csha:
                continue
            t1 = time.time()
            self.put_file(f"{STAGE}/c/{cname}", part)
            dt = time.time() - t1
            rate = len(part) / max(dt, 0.1) / 1024.0
            print(f"  {remote_name} {idx + 1}/{total} ({len(part) // 1024} KB in {dt:.1f}s, {rate:.1f} KB/s)", flush=True)
        j = self.shell(
            f"cat {STAGE}/c/{remote_name}.* > {STAGE}/{remote_name} && "
            f"sha256sum {STAGE}/{remote_name} && rm -f {STAGE}/c/{remote_name}.*",
            timeout=90,
        )
        out = j.get("stdout", "").strip()
        assert want_sha in out, f"assemble sha mismatch for {remote_name}: got {out}, want {want_sha}"
        print(f"VERIFIED {remote_name}: {want_sha[:16]} ({time.time() - t0:.0f}s)", flush=True)
        return want_sha


def main():
    ap = argparse.ArgumentParser(description="Stage a verified WeaverOS OTA bundle on the phone")
    ap.add_argument("--base", default="http://127.0.0.1:4760")
    ap.add_argument("--token", required=True)
    ap.add_argument("--bundle-dir", required=True, help="Directory with manifest.json and gzipped payloads")
    ap.add_argument("--id", required=True, help="Unique update ID")
    ap.add_argument("--title", required=True, help="Short human-readable update title")
    ap.add_argument("--notes", required=True, help="Semicolon-separated changelog items")
    args = ap.parse_args()

    dl = Devlink(args.base, args.token)
    m = json.load(open(os.path.join(args.bundle_dir, "manifest.json")))

    manifest_lines = [
        f"id={args.id}",
        f"title={args.title}",
        f"notes={args.notes}",
    ]

    dl.shell("mkdir -p /sdcard/.weaveros/ota/prev")

    # 1. Stage wtui-apps if present
    if m.get("want_apps_sha") and os.path.exists(os.path.join(args.bundle_dir, "wtui-apps.gz")):
        print("=== Staging wtui-apps ===", flush=True)
        dl.upload_chunked(os.path.join(args.bundle_dir, "wtui-apps.gz"), "wtui-apps.gz")
        want_apps = m["want_apps_sha"]
        j = dl.shell(
            f"gunzip -c {STAGE}/wtui-apps.gz > /sdcard/.weaveros/ota/pending-wtui-apps && "
            f"sha256sum /sdcard/.weaveros/ota/pending-wtui-apps",
            timeout=90,
        )
        assert want_apps in j.get("stdout", ""), f"wtui-apps sha mismatch: {j}"
        manifest_lines.append("apps_stage=/sdcard/.weaveros/ota/pending-wtui-apps")
        manifest_lines.append(f"apps_sha256={want_apps}")

    # 2. Stage phoned / mocord if present
    for key, fname, dst in [
        ("want_phoned_sha", "phoned.gz", "/sdcard/.weaveros/ota/pending-phoned"),
        ("want_mocord_sha", "mocord.gz", "/sdcard/.weaveros/ota/pending-mocord"),
    ]:
        fpath = os.path.join(args.bundle_dir, fname)
        if m.get(key) and os.path.exists(fpath):
            print(f"=== Staging {fname} ===", flush=True)
            dl.upload_chunked(fpath, fname)
            j = dl.shell(f"gunzip -c {STAGE}/{fname} > {dst} && sha256sum {dst}", timeout=90)
            assert m[key] in j.get("stdout", ""), f"{fname} sha mismatch: {j}"
            field = "phoned" if "phoned" in key else "mocord"
            manifest_lines.append(f"{field}_stage={dst}")
            manifest_lines.append(f"{field}_sha256={m[key]}")

    # 3. Stage user-linux.bin delta if present
    if m.get("patches") and m.get("want_img_sha"):
        print("=== Staging user-linux.bin delta ===", flush=True)
        dd_lines = []
        for p in m["patches"]:
            dl.upload_chunked(os.path.join(args.bundle_dir, p["file"]), p["file"])
            off = p["offset"]
            assert off % 4096 == 0, f"unaligned offset {off}"
            raw_name = p["file"][:-3]
            dd_lines.append(f"gunzip -c {STAGE}/{p['file']} > {STAGE}/{raw_name}")
            dd_lines.append(
                f"dd if={STAGE}/{raw_name} of=/sdcard/.weaveros/ota/pending-user-linux.bin "
                f"bs=4096 seek={off // 4096} conv=notrunc 2>/dev/null"
            )
        want_img = m["want_img_sha"]
        prev_img = m["prev_img_sha"]
        patch_cmd = (
            "set -e\n"
            "CUR_SHA=$(sha256sum /sdcard/.weaveros/ota/user-linux.bin | awk '{print $1}')\n"
            f'if [ "$CUR_SHA" != "{prev_img}" ]; then echo "BASE_MISMATCH:$CUR_SHA"; exit 1; fi\n'
            "cp -f /sdcard/.weaveros/ota/user-linux.bin /sdcard/.weaveros/ota/pending-user-linux.bin\n"
            + "\n".join(dd_lines)
            + "\nGOT=$(sha256sum /sdcard/.weaveros/ota/pending-user-linux.bin | awk '{print $1}')\n"
            'echo "ASSEMBLED_SHA=$GOT"\n'
            f'test "$GOT" = "{want_img}"\n'
        )
        j = dl.shell(patch_cmd, timeout=120)
        assert j.get("exit") == 0, f"delta patch failed: {j}"
        manifest_lines.append("image=/sdcard/.weaveros/ota/pending-user-linux.bin")
        manifest_lines.append(f"sha256={want_img}")

    # 4. Write pending.conf atomically so wtui prompts "Update now / Later"
    pending_text = "\n".join(manifest_lines) + "\n"
    dl.put_file(f"{STAGE}/pending.conf", pending_text.encode("utf-8"))
    j = dl.shell(
        f"cp -f {STAGE}/pending.conf /sdcard/.weaveros/ota/pending.conf.new && "
        f"mv -f /sdcard/.weaveros/ota/pending.conf.new /sdcard/.weaveros/ota/pending.conf && "
        f"rm -rf {STAGE} && sync && cat /sdcard/.weaveros/ota/pending.conf"
    )
    print("=== PENDING UPDATE READY ON PHONE ===", flush=True)
    print(j.get("stdout", ""), flush=True)


if __name__ == "__main__":
    main()
