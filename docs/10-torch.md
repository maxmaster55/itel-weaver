# IT9220 native flashlight

Recovered on 2026-11-06 from the phone's own stock dump. This is a native
PMIC driver for the existing RAM build; it does not need a running MOCOR
kernel. The control is verified in firmware. Light output still needs a
physical RAM-run test on the phone.

## Evidence and address discipline

Source: `dump/hello-20261106-092734/kernel.bin`, DHTB header at file offset
zero, ARM vectors at file offset `0x200`, payload runtime base `0x80e66000`.
SHA-256 of the payload (`file[0x200:]`):
`5bd156e6684fe7be69f8a9ddcff39cda3275d19339b49b5bb67187ec8d7e7a02`.

The older `/mnt/data/agent-scratch/itel-ida/KERNEL_IMG.i64` analyzes the
firmware package's payload at artificial base `0x20000000`. Its data offsets
differ from the phone dump. It was useful for decompilation, but its table
addresses must not be copied into the phone map. Every address below is a
runtime address checked against the phone dump.

The call chain is:

| Address | Verified meaning |
| --- | --- |
| UserImg `0x880d935c`, `0x880d9f98` | Veneers target Thumb `0x80eb5823` |
| `0x80eb5822` | `GPIO_SetTorch(on)`: calls generic product output with logical ID 9 |
| `0x80eb4c86` | Generic product output dispatcher; honors polarity and callback |
| `0x80eafd08` | Returns product configuration table `0x8194c510` |
| `0x8194c540` | Logical ID 9 record: `{9, 4, 1, 0xffff, 0x80eafcdd}` |
| `0x80eafcdc` | Callback calls analog device 5 with `on ? 90 : 0` |
| `0x8103f83a` | Analog dispatcher, selects device callback from initialized RAM |
| `0x80f471ac` | Returns analog table `0x81c221d8` |
| `0x81c22250` | Device 5 record: `{5, 100, 0, 0, 10, 0x80f47173}` |
| `0x80f47172` | Physical flashlight callback: enables/disables bit 15 of ADI `0x40608df4` |

The UserImg traces alongside those call sites explicitly say
`GPIO_SetTorch(FALSE)` and `GPIO_SetTorch(TRUE)`. The physical callback's
trace strings explicitly say `FLASHLIGHT open` and `FLASHLIGHT close`.
Logical GPIO 9 is a callback-backed product function; it is **not physical
GPIO 9**.

## Compressed initialized data

The analog table is in initialized RAM, not a direct file-backed segment.
The exact dump scatter header is at `0x8191d890` (file `0xab7a90`), and
the table begins at file `0xbcb558`. Its first record is:

```
source = 0x81a590ac
destination = 0x81c20000
output bytes = 0x6e884
decompressor = 0x8191d898
```

`src/re/scatter.py` transcribes that decompressor's literal/back-reference
routine. Its output ends at `0x81c8e884`, exactly matching the next RAM
region in the scatter table. The consumed compressed source ends at
`0x81a8f8b4`, four bytes before the next scatter source. This independently
recovers the analog device 5 record above.

Reproduce the table without modifying the input:

```sh
python3 src/re/scatter.py dump/hello-20261106-092734/kernel.bin
```

The decoder deliberately checks the exact phone-dump layout rather than
silently accepting another firmware version.

## Native implementation

Stock analog initialization at `0x80f46e4c` sets the shared LED module gate
(`0x40608c08 |= 0x200`), flashlight RTC clock (`0x40608c10 |= 0x1000`),
and the flashlight current-select low nibble (`0x40608df4 = (old & ~15) | 7`).
The physical callback then sets or clears bit 15 of `0x40608df4`.
The apparent analog value 90 is not 90% PWM: this callback treats any
nonzero argument as enabled and leaves the fixed current selection at 7.

`os/phone/torch.c` uses the existing fpdoom `adi_read`/`adi_write` transport.
Turning on applies those stock gates/current and enables bit 15. Turning
off clears only bit 15. Other PMIC bits are preserved. Existing fpdoom
backlight initialization already performs the stock shared LED setup;
this driver does not rerun it or alter the LCD current settings.

Bindings:

```c
int weaver_torch_set(int on); /* 1 if enable-bit readback matches request */
int weaver_torch_get(void);   /* current hardware enable bit */
```

Link `torch.o` into the phone target with normal C build flags. Call after
system initialization. The driver has no OS scheduler dependency, no
absolute calls into stock code, no flash writes and no GPIO guesses.
Register readback confirms the controller setting; it cannot confirm
optical output or current at the LED.

## Host checks

Run the production C driver against mock ADI registers using an available
host C compiler:

```sh
os/phone/tests/test-torch.sh
```

The test passes with `-std=c99 -Wall -Wextra -Werror` on 2026-11-06. It
checks enabling/disabling, repeated requests, preservation of unrelated
register bits, the stock current selection, clock gates, and failed enable
readback. Unexpected register accesses fail the test. The binary is written
to `/mnt/data/agent-scratch/itel-torch-check`; the test never accesses USB or
hardware. Optical output remains to be checked in a physical RAM run.
