#!/usr/bin/env python3
"""OTA stager daemon for the relay VM. Replaces the deleted scripts/ota-stage-edge.py
(one-shot stager); `ota-relay.py --once` is its one-shot equivalent and works the same
over USB (--base http://<phone>:...) or the EDGE tunnel.

  ota-relay.py --bundle-root DIR --token-file F [--base http://127.0.0.1:4760] [--once]

Bundles are DIR/<id>/bundle.json built by ota-publish.py. The NEWEST bundle is the one
with the highest integer `seq` in bundle.json (ties: newer bundle.json mtime).

Each cycle: wait for the phone, skip while a call is active, read one small state
snapshot (conf files + size/mtime of the watched files). Only when that snapshot or the
newest bundle changed does it hash files on the phone, decide what differs and stage it:
  * never stages an id listed in /sdcard/.weaveros/ota/bad-ids (phone rolled it back)
  * skips when installed.conf already names the bundle id, or every component matches
  * skips when the bundle id is already pending with identical shas
  * image: delta whose base sha equals the phone's installed copy, else the full gz
Staging ends by writing pending.conf atomically; the phone UI installs it. This tool
never flashes or reboots. Failures are logged with timestamps and retried with capped
exponential backoff; the daemon only exits on Ctrl-C/SIGTERM (or after --once).
Exit status with --once: 0 = done / nothing to do / deferred for a call, 1 = failed.
"""

import argparse
import sys
import time

import otalib
from otalib import IMAGE_INSTALLED, OtaError, CallActive, COMPONENTS, log


class CallGuard:
    """Raises CallActive if a call is up; asks the phone at most every `every` seconds."""

    def __init__(self, dl, every=20.0):
        self.dl, self.every, self.last = dl, every, 0.0

    def __call__(self):
        if time.monotonic() - self.last >= self.every:
            if self.dl.call_active():
                raise CallActive("a call started")
            self.last = time.monotonic()


def pending_matches(dl, st, wanted):
    """True if pending.conf names every wanted sha and the staged files really have it."""
    paths = {}
    for k, sha in wanted.items():
        if st.pending.get(k, "").lower() != sha:
            return False
        paths[k] = st.pending.get("image" if k == "sha256" else k[:-len("_sha256")] + "_stage")
        if not paths[k]:
            return False
    have = otalib.phone_shas(dl, paths.values())
    return all(have.get(paths[k]) == sha for k, sha in wanted.items())


def cycle(dl, args, memo):
    """One pass. Returns a short status string; raises OtaError on failure."""
    bundle = otalib.newest_bundle(args.bundle_root)
    if bundle is None:
        return "no bundle"
    dl.wait_link(args.link_wait)
    if dl.call_active():
        log("call active, deferring")
        return "call"
    st = otalib.read_phone_state(dl)
    key = (bundle.id, bundle.seq, st.fingerprint)
    if memo.get("done") == key:
        return "idle"
    if bundle.id in st.bad_ids:
        log(f"bundle {bundle.id} is in bad-ids (rolled back by the phone); not staging")
        memo["done"] = key
        return "bad id"
    pend_id = st.pending.get("id")
    if st.installed.get("id") == bundle.id and pend_id != bundle.id:
        log(f"bundle {bundle.id} is already installed (installed.conf)")
        memo["done"] = key
        return "installed"

    inst_paths = [IMAGE_INSTALLED] + [v[0] for v in COMPONENTS.values()]
    shas = otalib.phone_shas(dl, inst_paths)
    wanted = otalib.wanted_pending(bundle, shas)
    if not wanted:
        log(f"bundle {bundle.id}: phone already has every component")
        memo["done"] = key
        return "up to date"
    if pend_id == bundle.id and pending_matches(dl, st, wanted):
        log(f"bundle {bundle.id} is already pending with matching files")
        memo["done"] = key
        return "pending"
    log(f"staging bundle {bundle.id} ({', '.join(sorted(wanted))})")
    otalib.stage_bundle(dl, bundle, wanted, shas.get(IMAGE_INSTALLED, ""), CallGuard(dl))
    log(f"bundle {bundle.id} staged; pending.conf written")
    memo["done"] = (bundle.id, bundle.seq, otalib.read_phone_state(dl).fingerprint)
    return "staged"


def run(args, dl):
    memo, fails = {}, 0
    while True:
        try:
            status = cycle(dl, args, memo)
            fails = 0
            if status == "call":
                delay = min(args.call_retry, args.interval)
            else:
                delay = args.interval
            if args.once:
                return 0
        except CallActive as e:
            log(f"deferred: {e}")
            fails, delay = 0, min(args.call_retry, args.interval)
            if args.once:
                return 0
        except KeyboardInterrupt:
            raise
        except Exception as e:  # keep the daemon alive, but never hide what happened
            if not isinstance(e, OtaError):
                import traceback
                traceback.print_exc()
            fails += 1
            delay = min(args.interval, args.fail_base * 2 ** (fails - 1))
            log(f"cycle failed ({type(e).__name__}: {e}); attempt {fails}, retrying in {delay:.0f}s")
            if args.once:
                return 1
        time.sleep(delay)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bundle-root", required=True)
    ap.add_argument("--once", action="store_true", help="run one cycle and exit")
    ap.add_argument("--interval", type=float, default=600.0, help="seconds between polls (default 600)")
    ap.add_argument("--call-retry", type=float, default=60.0, help="seconds before re-checking after a call")
    ap.add_argument("--fail-base", type=float, default=30.0, help="first failure backoff (doubles, capped at --interval)")
    ap.add_argument("--link-wait", type=float, default=120.0, help="max seconds to wait for the phone per cycle")
    otalib.add_link_args(ap)
    args = ap.parse_args(argv)
    try:
        dl = otalib.devlink_from_args(args)
    except OtaError as e:
        print(f"ota-relay: {e}", file=sys.stderr)
        return 2
    try:
        return run(args, dl)
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
