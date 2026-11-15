#!/usr/bin/env python3
"""Transcribe a phone voice request (os/tools/phone-agent/PROMPT.md, "Voice requests").

    python3 os/tools/phone-agent/transcribe.py voice.wav [--lang ar] [--models large-v3-turbo,medium,small]
                                               [--budget 600] [--out transcript.json]

Runs faster-whisper on the CPU (int8). Tries the models in order; a model that
cannot be downloaded or loaded, or that runs past --budget seconds, is
dropped for the next one. Prints one JSON object (also written to --out):
{"text", "language", "model", "audio_s", "secs", "segments": [[start, end, text], ...]}
or {"error": ...} with exit status 2 when no model worked.

Needs: pip install faster-whisper (PyPI; brings its own ffmpeg libraries via
PyAV, so no apt ffmpeg). Models come from huggingface.co (Systran/... and
mobiuslabsgmbh/... repos); the environment must allow huggingface.co and *.hf.co.
"""
import argparse
import json
import os
import subprocess
import sys
import time

# faster-whisper names, or HF repo ids for models it has no short name for
MODELS = {
    "large-v3-turbo": "mobiuslabsgmbh/faster-whisper-large-v3-turbo",
    "turbo": "mobiuslabsgmbh/faster-whisper-large-v3-turbo",
}
# a hint in the request's own register: Egyptian Arabic about phone apps
PROMPT_AR = "طلب تطبيق للموبايل باللهجة المصرية: عايز تطبيق بيعمل كذا، زرار، شاشة، عداد، منبّه."


# plain HTTPS downloads (huggingface.co, then its *.hf.co CDN): the Xet
# transfer path stalled at 0 bytes in testing and needs one more host
os.environ.setdefault("HF_HUB_DISABLE_XET", "1")


def load_audio(path):
    """16 kHz mono float32 samples. Decoded here with PyAV rather than by
    faster-whisper: its decode_audio passes av.open(metadata_errors=...),
    which PyAV 16+ no longer takes (faster-whisper 1.2.1 with av 19 fails)."""
    import av
    import numpy as np

    out = []
    with av.open(path) as c:
        rs = av.AudioResampler(format="s16", layout="mono", rate=16000)
        for f in c.decode(audio=0):
            out += [g.to_ndarray().reshape(-1) for g in rs.resample(f)]
        out += [g.to_ndarray().reshape(-1) for g in rs.resample(None)]
    if not out:
        raise SystemExit("no audio in " + path)
    return np.concatenate(out).astype(np.float32) / 32768.0


def one(path, model, lang, threads):
    from faster_whisper import WhisperModel

    audio = load_audio(path)
    t0 = time.time()
    m = WhisperModel(MODELS.get(model, model), device="cpu", compute_type="int8", cpu_threads=threads)
    t1 = time.time()
    segs, info = m.transcribe(
        audio,
        language=lang or None,
        beam_size=5,
        vad_filter=True,
        initial_prompt=PROMPT_AR if lang == "ar" else None,
        condition_on_previous_text=False,
    )
    segs = [(round(s.start, 2), round(s.end, 2), s.text.strip()) for s in segs]
    return {
        "text": " ".join(s[2] for s in segs).strip(),
        "language": info.language,
        "language_p": round(info.language_probability, 3),
        "model": model,
        "audio_s": round(info.duration, 2),
        "load_s": round(t1 - t0, 1),
        "secs": round(time.time() - t1, 1),
        "segments": segs,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("audio")
    ap.add_argument("--lang", default="ar", help="language code, or '' to detect")
    ap.add_argument("--models", default="large-v3-turbo,medium,small")
    ap.add_argument("--budget", type=int, default=600, help="seconds per model attempt (load + run)")
    ap.add_argument("--threads", type=int, default=os.cpu_count() or 4)
    ap.add_argument("--out")
    ap.add_argument("--one", help=argparse.SUPPRESS)
    a = ap.parse_args()
    if a.one:
        print(json.dumps(one(a.audio, a.one, a.lang, a.threads), ensure_ascii=False))
        return
    errors = []
    for model in [m.strip() for m in a.models.split(",") if m.strip()]:
        cmd = [sys.executable, os.path.abspath(__file__), a.audio, "--one", model, "--lang", a.lang, "--threads", str(a.threads)]
        t0 = time.time()
        try:
            p = subprocess.run(cmd, capture_output=True, text=True, timeout=a.budget)
        except subprocess.TimeoutExpired:
            errors.append(f"{model}: over {a.budget} s")
            print(f"transcribe: {model} took over {a.budget} s, trying the next model", file=sys.stderr)
            continue
        if p.returncode == 0 and p.stdout.strip():
            r = json.loads(p.stdout.strip().splitlines()[-1])
            r["wall_s"] = round(time.time() - t0, 1)
            if errors:
                r["skipped"] = errors
            s = json.dumps(r, ensure_ascii=False, indent=1)
            if a.out:
                open(a.out, "w", encoding="utf-8").write(s + "\n")
            print(s)
            return
        tail = (p.stderr.strip().splitlines() or ["failed"])[-1]
        errors.append(f"{model}: {tail[:300]}")
        print(f"transcribe: {model} failed: {tail[:300]}", file=sys.stderr)
    r = {"error": "no model could transcribe", "attempts": errors}
    if a.out:
        open(a.out, "w", encoding="utf-8").write(json.dumps(r, ensure_ascii=False) + "\n")
    print(json.dumps(r, ensure_ascii=False, indent=1))
    sys.exit(2)


if __name__ == "__main__":
    main()
