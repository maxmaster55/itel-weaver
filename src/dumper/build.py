#!/usr/bin/env python3
"""Build the one-file itel-dump (or itel-flash) executable for the current OS.

    pip install -r src/dumper/requirements.txt pyinstaller==6.11.1
    python3 src/dumper/build.py [--tool flash] [--pac stock.pac | --zip stock.zip]

The stock loaders (FDL1/FDL2) are embedded when a .pac/.zip is given or can
be downloaded, so the executable works offline.  Without them it still runs
and finds or downloads the loaders itself.  Output: src/dumper/dist/.
"""
import argparse
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import itel_dump as d  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pac")
    ap.add_argument("--zip")
    ap.add_argument("--no-loaders", action="store_true")
    ap.add_argument("--tool", choices=("dump", "flash", "debug"), default="dump")
    a = ap.parse_args()

    work = Path(tempfile.mkdtemp(prefix="itel-dump-build-"))
    loaders = work / "loaders"
    loaders.mkdir()
    have = False
    if not a.no_loaders:
        try:
            if a.pac:
                ent = d.pac_extract(Path(a.pac))
                f1, f2 = ent["FDL"][0], ent["FDL2"][0]
            else:
                z = Path(a.zip) if a.zip else work / d.STOCK_ZIP_NAME
                if not z.exists():
                    d.download_stock_zip(z)
                f1, f2 = d.loaders_from_zip(z)
            d.check_loader("FDL1", f1, d.FDL1_SHA256, "build", False)
            d.check_loader("FDL2", f2, d.FDL2_SHA256, "build", False)
            (loaders / "fdl1.bin").write_bytes(f1)
            (loaders / "fdl2.bin").write_bytes(f2)
            have = True
            print("embedding the stock loaders")
        except Exception as e:  # noqa: BLE001
            print(f"WARNING: building without embedded loaders: {e}")

    sep = ";" if platform.system() == "Windows" else ":"
    tool = f"itel-{a.tool}"
    name = {"Windows": f"{tool}-windows", "Linux": f"{tool}-linux",
            "Darwin": f"{tool}-macos"}.get(platform.system(), tool)
    cmd = [sys.executable, "-m", "PyInstaller", "--onefile", "--console", "--clean",
           "--noconfirm", "--name", name,
           "--distpath", str(HERE / "dist"), "--workpath", str(work / "build"),
           "--specpath", str(work),
           "--collect-all", "libusb_package",
           "--hidden-import", "usb.backend.libusb1",
           "--hidden-import", "serial.tools.list_ports"]
    if have:
        cmd += ["--add-data", f"{loaders}{sep}loaders"]
    cmd += ["--paths", str(HERE)]
    cmd.append(str(HERE / {"flash": "itel_flash.py", "debug": "itel_debug.py"}.get(a.tool, "itel_dump.py")))
    print(" ".join(cmd))
    subprocess.check_call(cmd)
    shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
