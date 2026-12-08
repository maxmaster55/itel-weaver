#!/usr/bin/env python3
"""Shared OTA code: devlink client, resumable chunked upload, bundle format, staging.

Used by ota-publish.py (PC, builds bundles) and ota-relay.py (relay daemon, stages
them on the phone). The stager NEVER flashes or reboots: it only uploads, verifies
and writes /sdcard/.weaveros/ota/pending.conf, which the phone UI (apps/ota.rs)
turns into the "Update now / Later" prompt.

Facts taken from os/linux/tui/src/devsvc.rs (not from docs):
  * auth is the `X-Token` header; GET / needs no token.
  * PUT /files?path=P writes atomically (tmp + rename), max 4 MB per call, and is
    REFUSED (403) under /sdcard/.weaveros, so staging happens in /sdcard/ota-stage-<id>
    and the final files are moved into /sdcard/.weaveros/ota with the shell.
  * POST /shell?timeout=N (N clamped to 1..120) returns
    {exit, timed_out, ms, stdout, stderr, cut}; 403 when the owner switched the
    shell off, 429 when another command is running (retryable).
  * GET /call returns {state: "idle"|"active"|..., calls: [...]}.
"""

import argparse
import gzip
import hashlib
import http.client
import json
import os
import re
import shlex
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

IMAGE_SIZE = 18350080
IMAGE_MAGIC = b"DHTB"
PAGE = 4096
CHUNK = 131072
BUNDLE_FORMAT = 1

OTA_DIR = "/sdcard/.weaveros/ota"
IMAGE_INSTALLED = OTA_DIR + "/user-linux.bin"
IMAGE_PENDING = OTA_DIR + "/pending-user-linux.bin"
PENDING_CONF = OTA_DIR + "/pending.conf"
INSTALLED_CONF = OTA_DIR + "/installed.conf"
BAD_IDS = OTA_DIR + "/bad-ids"
STAGE_PREFIX = "/sdcard/ota-stage-"
MIN_MARGIN = 8 << 20  # free space kept beyond what staging needs

# name -> (installed path on the phone, pending path, pending.conf key prefix)
COMPONENTS = {
    "apps": ("/sdcard/.weaveros/bin/wtui-apps", OTA_DIR + "/pending-wtui-apps", "apps"),
    "phoned": ("/sdcard/.weaveros/mocord/phoned", OTA_DIR + "/pending-phoned", "phoned"),
    "mocord": ("/sdcard/.weaveros/mocord/mocord", OTA_DIR + "/pending-mocord", "mocord"),
}
ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")


class OtaError(Exception):
    """Base class: anything the OTA tools report instead of crashing on."""


class LinkError(OtaError):
    """The phone could not be reached (retryable later)."""


class DevlinkError(OtaError):
    """devlink answered with a non-retryable error (401, 403, 404, ...)."""


class StageError(OtaError):
    """Staging failed verification or a phone-side command failed."""


class CallActive(OtaError):
    """A call is in progress; staging is deferred."""


def log(msg):
    print(time.strftime("%Y-%m-%d %H:%M:%S"), msg, flush=True)


def sha256_bytes(b):
    return hashlib.sha256(b).hexdigest()


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for blk in iter(lambda: f.read(1 << 20), b""):
            h.update(blk)
    return h.hexdigest()


def gz_bytes(data):
    """Deterministic gzip (no mtime, no filename)."""
    return gzip.compress(data, compresslevel=9, mtime=0)


def check_id(i):
    if not isinstance(i, str) or not ID_RE.match(i):
        raise OtaError(f"bad id {i!r}: use letters, digits, '.', '_', '-' (max 64)")
    return i


def one_line(s):
    return " ".join(str(s).split())


def parse_conf(text):
    """key=value lines as ota.rs/conf.rs reads them (# comments, quotes trimmed)."""
    out = {}
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("#") or "=" not in line:
            continue
        k, v = line.split("=", 1)
        out[k.strip()] = v.strip().strip('"')
    return out


def read_image(path):
    with open(path, "rb") as f:
        data = f.read()
    if len(data) != IMAGE_SIZE:
        raise OtaError(f"{path}: {len(data)} bytes, expected exactly {IMAGE_SIZE}")
    if data[:4] != IMAGE_MAGIC:
        raise OtaError(f"{path}: does not start with {IMAGE_MAGIC!r}")
    return data


# ---------------------------------------------------------------- devlink client

def load_token(token_file=None, env=None):
    """Token from a file (preferred, keeps it out of argv) or $DEVLINK_TOKEN."""
    env = os.environ if env is None else env
    if token_file:
        try:
            tok = open(token_file).read().strip()
        except OSError as e:
            raise OtaError(f"cannot read token file {token_file}: {e}")
    else:
        tok = env.get("DEVLINK_TOKEN", "").strip()
    if not tok:
        raise OtaError("no token: pass --token-file FILE or set DEVLINK_TOKEN")
    return tok


def add_link_args(ap):
    ap.add_argument("--base", default="http://127.0.0.1:4760", help="devlink base URL")
    ap.add_argument("--token-file", help="file holding the devlink token (else env DEVLINK_TOKEN)")
    ap.add_argument("--retries", type=int, default=6, help="retries per devlink request")
    ap.add_argument("--backoff-base", type=float, default=2.0, help="first retry delay, seconds (doubles)")
    ap.add_argument("--backoff-cap", type=float, default=60.0, help="longest retry delay, seconds")


def devlink_from_args(args):
    return Devlink(args.base, load_token(args.token_file), retries=args.retries,
                   backoff_base=args.backoff_base, backoff_cap=args.backoff_cap)


class Devlink:
    def __init__(self, base, token, retries=6, backoff_base=2.0, backoff_cap=60.0):
        self.base = base.rstrip("/")
        self.token = token
        self.retries = retries
        self.backoff_base = backoff_base
        self.backoff_cap = backoff_cap

    def _send(self, method, path, data, timeout):
        r = urllib.request.Request(self.base + path, data=data, method=method)
        r.add_header("X-Token", self.token)
        try:
            with urllib.request.urlopen(r, timeout=timeout) as resp:
                return resp.status, resp.read()
        except urllib.error.HTTPError as e:
            return e.code, e.read()

    def request(self, method, path, data=None, timeout=60):
        """One logical request with capped exponential backoff on transient errors.

        Transient: connection/timeout errors, HTTP 429 and 5xx. Anything else
        (401/403/404/...) raises DevlinkError at once.
        """
        last = ""
        for attempt in range(self.retries + 1):
            try:
                status, body = self._send(method, path, data, timeout)
            except (OSError, http.client.HTTPException) as e:  # URLError is an OSError
                last = f"{type(e).__name__}: {e}"
            else:
                if status == 200:
                    return body
                text = body[:200].decode("utf-8", "replace")
                if status == 429 or status >= 500:
                    last = f"HTTP {status} {text}"
                else:
                    raise DevlinkError(f"{method} {path.split('?')[0]}: HTTP {status} {text}")
            if attempt < self.retries:
                delay = min(self.backoff_cap, self.backoff_base * 2 ** attempt)
                log(f"  {method} {path.split('?')[0]} failed ({last}); retry {attempt + 1}/{self.retries} in {delay:.1f}s")
                time.sleep(delay)
        raise LinkError(f"{method} {path.split('?')[0]}: gave up after {self.retries + 1} tries ({last})")

    def wait_link(self, max_wait):
        """Block until GET / answers, at most max_wait seconds, else LinkError."""
        deadline = time.monotonic() + max_wait
        delay = max(self.backoff_base, 0.01)
        while True:
            try:
                status, _ = self._send("GET", "/", None, 10)
                if status == 200:
                    return
                last = f"HTTP {status}"
            except (OSError, http.client.HTTPException) as e:
                last = f"{type(e).__name__}: {e}"
            if time.monotonic() + delay > deadline:
                raise LinkError(f"phone link down for {max_wait:.0f}s ({last})")
            time.sleep(delay)
            delay = min(self.backoff_cap, delay * 2)

    def shell(self, cmd, timeout=60):
        """Run a command on the phone; returns its stdout. Non-zero exit raises StageError."""
        timeout = max(1, min(int(timeout), 120))
        body = self.request("POST", f"/shell?timeout={timeout}", cmd.encode(), timeout=timeout + 25)
        try:
            j = json.loads(body.decode())
        except ValueError as e:
            raise StageError(f"shell reply is not JSON: {e}")
        if j.get("timed_out") or j.get("exit") != 0:
            raise StageError(f"shell failed (exit={j.get('exit')} timed_out={j.get('timed_out')}): "
                             f"{cmd[:160]!r}: {j.get('stderr', '')[:200]}")
        if j.get("cut"):
            raise StageError(f"shell output truncated: {cmd[:160]!r}")
        return j.get("stdout", "")

    def put_file(self, remote_path, data):
        q = urllib.parse.urlencode({"path": remote_path})
        j = json.loads(self.request("PUT", f"/files?{q}", data, timeout=120).decode())
        if j.get("bytes") != len(data):
            raise StageError(f"PUT {remote_path}: phone stored {j.get('bytes')} of {len(data)} bytes")

    def call_active(self):
        j = json.loads(self.request("GET", "/call", timeout=20).decode())
        return bool(j.get("calls")) or j.get("state", "idle") not in ("idle", "no modem")


def q(s):
    return shlex.quote(s)


# ---------------------------------------------------------------------- bundle

class Bundle:
    """DIR/bundle.json plus the gz payloads it names (see ota-publish.py for the schema)."""

    def __init__(self, path):
        self.dir = path
        try:
            with open(os.path.join(path, "bundle.json")) as f:
                self.j = json.load(f)
        except (OSError, ValueError) as e:
            raise OtaError(f"{path}: unreadable bundle.json: {e}")
        j = self.j
        if j.get("format") != BUNDLE_FORMAT:
            raise OtaError(f"{path}: unsupported bundle format {j.get('format')!r}")
        self.id = check_id(j.get("id"))
        self.seq = j.get("seq")
        if not isinstance(self.seq, int):
            raise OtaError(f"{path}: seq must be an integer")
        self.title = one_line(j.get("title") or f"WeaverOS {self.id}")
        self.notes = [one_line(n) for n in j.get("notes", []) if one_line(n)]
        self.image = j.get("image")
        self.components = j.get("components", {})
        self.deltas = {d["base_sha256"]: d for d in j.get("deltas", [])}
        if not self.image and not self.components:
            raise OtaError(f"{path}: bundle carries nothing")

    def verify_local(self, rec):
        p = os.path.join(self.dir, rec["file"])
        try:
            size = os.path.getsize(p)
        except OSError as e:
            raise OtaError(f"bundle file missing: {p}: {e}")
        if size != rec["size"] or sha256_file(p) != rec["sha256"]:
            raise OtaError(f"bundle file corrupt (size/sha mismatch): {p}")
        return p


def newest_bundle(root):
    """Valid bundle with the highest `seq` (ties: newer bundle.json mtime); invalid ones are logged and skipped."""
    best = None
    try:
        names = sorted(os.listdir(root))
    except OSError as e:
        raise OtaError(f"bundle root {root}: {e}")
    for n in names:
        d = os.path.join(root, n)
        jp = os.path.join(d, "bundle.json")
        # a dot directory is a bundle still being copied in (ota-push-relay.sh)
        if n.startswith(".") or not os.path.isfile(jp):
            continue
        try:
            b = Bundle(d)
        except OtaError as e:
            log(f"skipping bundle {n}: {e}")
            continue
        key = (b.seq, os.path.getmtime(jp))
        if best is None or key > best[0]:
            best = (key, b)
    return best[1] if best else None


# ------------------------------------------------------------- phone inspection

class PhoneState:
    def __init__(self, pending, installed, bad_ids, fingerprint):
        self.pending, self.installed, self.bad_ids, self.fingerprint = pending, installed, bad_ids, fingerprint


def watched_paths():
    return [IMAGE_INSTALLED, IMAGE_PENDING] + [v[0] for v in COMPONENTS.values()] + [v[1] for v in COMPONENTS.values()]


def read_phone_state(dl):
    """One small shell call: the three conf files plus size/mtime of every watched file."""
    cmd = (f"printf '\\n##pending\\n'; cat {q(PENDING_CONF)} 2>/dev/null; "
           f"printf '\\n##installed\\n'; cat {q(INSTALLED_CONF)} 2>/dev/null; "
           f"printf '\\n##bad\\n'; cat {q(BAD_IDS)} 2>/dev/null; "
           f"printf '\\n##files\\n'; ls -ln {' '.join(q(p) for p in watched_paths())} 2>/dev/null; true")
    sections, cur = {}, None
    for line in dl.shell(cmd, timeout=30).splitlines():
        if line.startswith("##") and line[2:] in ("pending", "installed", "bad", "files"):
            cur = sections.setdefault(line[2:], [])
        elif cur is not None:
            cur.append(line)
    if len(sections) != 4:
        raise StageError("phone state reply incomplete")
    return PhoneState(
        parse_conf("\n".join(sections["pending"])),
        parse_conf("\n".join(sections["installed"])),
        {l.strip() for l in sections["bad"] if l.strip()},
        "\n".join(sections["files"]) + "\n" + "\n".join(sections["pending"]) + "\n".join(sections["installed"]),
    )


def phone_shas(dl, paths):
    """sha256 of each existing path (one shell call per file, each <= 120 s); missing -> absent."""
    out = {}
    for p in paths:
        txt = dl.shell(f"[ -f {q(p)} ] && sha256sum {q(p)}; true", timeout=120).split()
        if txt:
            out[p] = txt[0].lower()
    return out


def wanted_pending(bundle, shas):
    """pending.conf keys for the components whose phone sha differs from the bundle."""
    want = {}
    if bundle.image and shas.get(IMAGE_INSTALLED) != bundle.image["sha256"]:
        want["sha256"] = bundle.image["sha256"]
    for name, (inst, _pend, key) in COMPONENTS.items():
        c = bundle.components.get(name)
        if c and shas.get(inst) != c["sha256"]:
            want[key + "_sha256"] = c["sha256"]
    return want


# ---------------------------------------------------------------------- staging

def stage_dir(bundle_id):
    return STAGE_PREFIX + bundle_id


def stage_name(rec_file):
    return rec_file.replace("/", "__")


def check_space(dl, need):
    out = dl.shell("df -Pk /sdcard | tail -n 1", timeout=20).split()
    try:
        free = int(out[3]) * 1024
    except (IndexError, ValueError):
        raise StageError(f"cannot parse df output: {out}")
    if free < need + MIN_MARGIN:
        raise StageError(f"not enough space on /sdcard: {free >> 20} MB free, need {(need + MIN_MARGIN) >> 20} MB")
    return free


def cleanup_stale_stages(dl, keep):
    dl.shell(f"for d in {STAGE_PREFIX}*; do [ -d \"$d\" ] || continue; "
             f"[ \"$d\" = {q(keep)} ] || {{ echo \"removing $d\"; rm -rf \"$d\"; }}; done; true", timeout=60)


def _parse_sums(text):
    out = {}
    for line in text.splitlines():
        parts = line.split(None, 1)
        if len(parts) == 2:
            out[parts[1].strip()] = parts[0].lower()
    return out


def upload_files(dl, bundle, stage, recs, guard=lambda: None):
    """Upload gz files [{file,sha256,size}] into `stage`, resumable and verified on the phone.

    Files <= CHUNK go as one PUT; bigger ones as CHUNK pieces in stage/c/<sha16>/NNNNN
    that are skipped when already present with the right sha, then concatenated.
    """
    have = _parse_sums(dl.shell(f"sha256sum {q(stage)}/*.gz {q(stage)}/c/*/* 2>/dev/null; true", timeout=120))
    todo = []
    for rec in recs:
        dst = f"{stage}/{stage_name(rec['file'])}"
        if have.get(dst) == rec["sha256"]:
            log(f"  already staged: {rec['file']}")
            continue
        todo.append((rec, dst))
    for rec, dst in todo:
        data = open(bundle.verify_local(rec), "rb").read()
        t0 = time.time()
        if len(data) <= CHUNK:
            guard()
            dl.put_file(dst, data)
        else:
            cdir = f"{stage}/c/{rec['sha256'][:16]}"
            total = (len(data) + CHUNK - 1) // CHUNK
            for idx in range(total):
                part = data[idx * CHUNK:(idx + 1) * CHUNK]
                cpath = f"{cdir}/{idx:05d}"
                if have.get(cpath) == sha256_bytes(part):
                    continue
                guard()
                t1 = time.time()
                dl.put_file(cpath, part)
                dt = max(time.time() - t1, 0.01)
                log(f"  {rec['file']} chunk {idx + 1}/{total} ({len(part) >> 10} KB, {len(part) / dt / 1024:.1f} KB/s)")
            dl.shell(f"cat {q(cdir)}/* > {q(dst + '.part')} && mv -f {q(dst + '.part')} {q(dst)} && rm -rf {q(cdir)}", timeout=90)
        log(f"  uploaded {rec['file']} ({len(data) >> 10} KB in {time.time() - t0:.0f}s)")
    if recs:
        sums = _parse_sums(dl.shell(f"sha256sum {' '.join(q(stage + '/' + stage_name(r['file'])) for r in recs)}", timeout=120))
        bad = [r for r in recs if sums.get(f"{stage}/{stage_name(r['file'])}") != r["sha256"]]
        if bad:
            for r in bad:
                dl.shell(f"rm -rf {q(stage + '/' + stage_name(r['file']))} {q(stage + '/c/' + r['sha256'][:16])}; true")
            raise StageError("staged file(s) failed sha check, removed for retry: " + ", ".join(r["file"] for r in bad))


def _gunzip_verified(dl, gz_path, out_path, want_sha):
    dl.shell(f"gunzip -c {q(gz_path)} > {q(out_path)}", timeout=120)
    got = (dl.shell(f"sha256sum {q(out_path)}", timeout=120).split() or [""])[0].lower()
    if got != want_sha:
        dl.shell(f"rm -f {q(out_path)}; true")
        raise StageError(f"{out_path}: sha {got} != expected {want_sha}")


def _assemble_delta(dl, bundle, delta, stage, tmp):
    base = delta["base_sha256"]
    dl.shell(f"cp -f {q(IMAGE_INSTALLED)} {q(tmp)}", timeout=120)
    patches = delta["patches"]
    for i in range(0, len(patches), 8):
        cmds = []
        for p in patches[i:i + 8]:
            if p["offset"] % PAGE:
                raise StageError(f"unaligned patch offset {p['offset']}")
            gz = f"{stage}/{stage_name(p['file'])}"
            raw = gz[:-3]
            cmds.append(f"gunzip -c {q(gz)} > {q(raw)} && "
                        f"dd if={q(raw)} of={q(tmp)} bs={PAGE} seek={p['offset'] // PAGE} conv=notrunc 2>/dev/null && rm -f {q(raw)}")
        dl.shell(" && ".join(cmds), timeout=120)
    got = (dl.shell(f"sha256sum {q(tmp)}", timeout=120).split() or [""])[0].lower()
    if got != delta["target_sha256"]:
        dl.shell(f"rm -f {q(tmp)}; true")
        raise StageError(f"delta result sha {got} != target (installed copy is not base {base[:12]}?)")


def stage_bundle(dl, bundle, wanted, phone_image_sha, guard=lambda: None):
    """Stage the components in `wanted` (pending.conf keys) and write pending.conf. Returns the conf text."""
    stage = stage_dir(bundle.id)
    uploads, steps = [], []   # steps: ("image-full"|"image-delta"|"component", ...)
    need = 0
    if "sha256" in wanted:
        img = bundle.image
        delta = bundle.deltas.get(phone_image_sha)
        if delta and sum(p["gz_size"] for p in delta["patches"]) < img["gz"]["size"]:
            log(f"image: delta from {phone_image_sha[:12]} ({len(delta['patches'])} patches)")
            uploads += [dict(file=p["file"], sha256=p["gz_sha256"], size=p["gz_size"]) for p in delta["patches"]]
            steps.append(("image-delta", delta))
        else:
            log("image: full (no usable delta for phone's installed copy)")
            uploads.append(img["gz"])
            steps.append(("image-full", img))
        need += img["size"]
    for name, (_inst, _pend, key) in COMPONENTS.items():
        if key + "_sha256" in wanted:
            c = bundle.components[name]
            uploads.append(c["gz"])
            steps.append(("component", name, c))
            need += c["size"]
    need += sum(r["size"] for r in uploads)
    check_space(dl, need)
    cleanup_stale_stages(dl, stage)
    dl.shell(f"mkdir -p {q(stage)} {q(OTA_DIR)}", timeout=20)
    upload_files(dl, bundle, stage, uploads, guard)

    # Everything is verified on the phone. From here the old pending.conf must go,
    # because the pending-* files it names are about to be replaced.
    guard()
    log("finalizing on the phone")
    dl.shell(f"rm -f {q(PENDING_CONF)}", timeout=20)
    lines = [f"id={bundle.id}", f"title={bundle.title}", f"notes={';'.join(n.replace(';', ',') for n in bundle.notes)}"]
    keep = set()
    for st in steps:
        if st[0].startswith("image"):
            tmp = IMAGE_PENDING + ".tmp"
            if st[0] == "image-delta":
                _assemble_delta(dl, bundle, st[1], stage, tmp)
            else:
                _gunzip_verified(dl, f"{stage}/{stage_name(bundle.image['gz']['file'])}", tmp, bundle.image["sha256"])
            dl.shell(f"mv -f {q(tmp)} {q(IMAGE_PENDING)}", timeout=20)
            lines += [f"image={IMAGE_PENDING}", f"sha256={bundle.image['sha256']}"]
            keep.add(IMAGE_PENDING)
        else:
            _, name, c = st
            _inst, pend, key = COMPONENTS[name]
            tmp = pend + ".tmp"
            _gunzip_verified(dl, f"{stage}/{stage_name(c['gz']['file'])}", tmp, c["sha256"])
            dl.shell(f"mv -f {q(tmp)} {q(pend)}", timeout=20)
            lines += [f"{key}_stage={pend}", f"{key}_sha256={c['sha256']}"]
            keep.add(pend)
    stale = [p for p in [IMAGE_PENDING] + [v[1] for v in COMPONENTS.values()] if p not in keep]
    if stale:
        dl.shell("rm -f " + " ".join(q(p) for p in stale), timeout=20)
    text = "\n".join(lines) + "\n"
    dl.put_file(f"{stage}/pending.conf", text.encode())
    dl.shell(f"cp -f {q(stage + '/pending.conf')} {q(PENDING_CONF + '.new')} && mv -f {q(PENDING_CONF + '.new')} {q(PENDING_CONF)} && sync", timeout=30)
    dl.shell(f"rm -rf {q(stage)}", timeout=60)
    return text
