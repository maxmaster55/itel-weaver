#!/usr/bin/env python3
"""Compare the Linux GSM DSP driver's register sequences with the stock kernel's.

  nix develop .#kernel -c python3 src/re/gsmdsp_driver_check.py dump/hello-*/kernel.bin

1. src/re/gsmdsp_boot_emu.py runs the stock code in Unicorn and records what
   it writes (DSP start, restart, mailbox set-up, interrupt to the DSP, mailbox
   interrupts, a plotted frame instruction, a response read).
2. src/re/gsmdsp_driver_check.c is built for the PC around the driver's own
   sequence file (os/linux/kernel/drivers/itel/ums9117-gsmdsp-seq.h) and
   records what that writes.
3. The two must agree, write for write. PC only; nothing touches a phone.
"""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent


def main():
    image = sys.argv[1]
    with tempfile.TemporaryDirectory() as tmp:
        stock_json = Path(tmp) / "stock.json"
        subprocess.run([sys.executable, str(here / "gsmdsp_boot_emu.py"), image,
                        f"--json={stock_json}"], check=True, stdout=subprocess.DEVNULL)
        stock = json.loads(stock_json.read_text())
        exe = Path(tmp) / "drv"
        subprocess.run(["cc", "-O1", "-Wall", "-Wextra", "-Werror", "-o", str(exe),
                        str(here / "gsmdsp_driver_check.c")], check=True)
        drv = json.loads(subprocess.run(
            [str(exe), stock["frameinst_meas"], stock["frameinst_idle"]],
            check=True, capture_output=True, text=True).stdout)

    results = []

    def check(name, got, want):
        ok = got == want
        results.append(ok)
        print(f"{'ok  ' if ok else 'FAIL'} {name}")
        if not ok:
            print(f"       driver: {got}\n       stock:  {want}")

    mmio = lambda seq: [w for w in seq if not w[0].startswith("0x80")]
    check("cold start = stock 0x8119941e (7 register writes, same order and values)",
          mmio(drv["cold_start"]), stock["boot"])
    # stock's cold start never writes the ready word (only the restart does); with
    # it set to 1 first the DSP stalls after its first boot marker (docs/modem.md §7.2)
    check("cold start leaves the ready word alone, as stock 0x8119941e does",
          [w for w in drv["cold_start"] if w[0] == stock["ready_word_mode0"]], [])
    check("restart = stock 0x80f3f8a8, layer-1 mode 0 (6 writes)",
          drv["restart"], stock["restart_mode0"])
    check("stop = the first two writes of the stock start",
          drv["stop"], stock["boot"][:2])
    check("handshake words cleared as stock 0x80f3f6b8 does",
          drv["clear_shared"], stock["shm_init"][:3])
    check("boot vector is image offset 0x80 in DSP words",
          [w[1] for w in drv["cold_start"] if w[0] == "0x402e0250"],
          [hex((0x80120000 + 0x80) >> 1)])
    check("mailbox set-up = stock 0x815252c2", drv["mbox_init"], stock["mbox_init"])
    check("interrupt to the DSP = stock 0x811ecf64 (core 2, message 0)",
          drv["irq_to_dsp"], stock["irq_to_dsp"])
    check("interrupt to the DSP reports success", drv["irq_to_dsp_ok"], [1])
    check("a full DSP inbox refuses the send", drv["send_full"], [0])
    check("inbox interrupt = stock 0x81525024", drv["mbox_tx_irq"], stock["mbox_tx_irq"])
    check("outbox interrupt = stock 0x81525194 (pop, then acknowledge)",
          drv["mbox_rx"], stock["mbox_rx"])
    check("outbox message is attributed to core 2", drv["mbox_rx_core"], [2])
    check("outbox count: empty, full, wrapped", drv["rx_counts"], [0, 0x40, 0x40 - 0x3E + 1])
    check("two frame instructions land where stock 0x81476854 puts them",
          drv["frameinst_slots_1_2"], [stock["frameinst_meas"] + stock["frameinst_idle"]])
    check("FrameInst write index after two frames", drv["frameinst_in"], [stock["frameinst_in"]])
    check("FrameInst queue takes 25 of 26 slots, then refuses",
          drv["frames_until_full"], [25])
    check("response read = stock 0x814792e2", drv["resp"], stock["resp"])
    check("RespQ read index after one response", drv["resp_out"], [stock["resp_out"]])
    check("empty RespQ reads nothing", drv["resp_again"], [0])
    check("command bytes land in slot 1, little endian",
          drv["command_slot_1"], [stock["command_slot_1"]])
    check("stock command writer advances index", stock["command_in"], 1)
    check("command queue has seven usable slots", drv["commands_until_full"], [7])
    check("command queue wraps to slot zero", drv["command_wrap"], [1, 0])
    check("corrupt command/frame/response indices are refused",
          drv["invalid_indices"], [0, 0, 0])
    check("stock loads the GSM DSP partition where the driver's image area is",
          [l for l in stock["load"] if "GSM" in l[0]],
          [["BML GSM DSP Code Partition", "0x80120000", "0x300000"]])
    check("stock's pointer table matches the driver's layout",
          [stock["pointers"]["0x24"], stock["pointers"]["0x28"], stock["pointers"]["0x34"]],
          ["0x80100000", "0x10c00", "0x803a8000"])
    check("stock mailbox interrupts are SPI 68 and 69 (device tree)",
          [i[0] for i in stock["mbox_irqs"]], [68, 69])
    dts = (here.parent.parent / "os/linux/kernel/it9220.dts").read_text()
    node = dts[dts.index("gsmdsp@80100000"):]
    check("device tree node carries those addresses",
          all(s in node for s in ("0x402e0000", "0x400a0000", "0x400a8000",
                                  "<0x80100000 0x320000>", "<0x00010c00 0x1000>",
                                  "<0 68 4>", "<0 69 4>")), True)
    print(f"{sum(results)} of {len(results)} checks pass")
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
