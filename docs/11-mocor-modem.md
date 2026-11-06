# Stock MOCOR modem interface: exact-dump evidence

Verified statically on 2026-11-06. These findings identify stock entry points;
they do not make the current bare-metal WeaverOS RAM build capable of calls,
SMS or mobile data. No modem function was executed, no call or SMS was made,
and no phone partition was written during this work. There is deliberately no
callable binding yet.

The machine-readable evidence is [`src/re/mocor-modem.json`](../src/re/mocor-modem.json).
It records raw import words, exact kernel entry bytes, source-image hashes,
observed arguments, uncertainty and event identifiers. Function labels in that
file describe observed behavior; they are not recovered SDK declarations.

## Use the phone's exact kernel

| Image | SHA-256 | Address of file offset zero |
| --- | --- | --- |
| `dump/hello-20261106-092734/kernel.bin` | `de89d6c9d8bd2f1b80e794d51c4ef1dfe7b5e7ed66be507f58c5501a12cf7207` | `0x80e65e00` |
| `dump/backup-20261106-093440/user.bin` | `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf` | `0x88000000` |

Both have a 512-byte DHTB header. Kernel payload starts at `0x80e66000`;
User payload starts at `0x88000200`.

**The older `KERNEL_IMG.i64` / `work/KERNEL_IMG.elf` is a different kernel
image, not merely the same image at a different base.** Its payload SHA-256 is
`8355dfde25661902c05cbb9cfaa3f66928b4a41d590935475be355220f10503f`;
the phone's kernel payload SHA-256 is
`5bd156e6684fe7be69f8a9ddcff39cda3275d19339b49b5bb67187ec8d7e7a02`.
Matching entry bytes occur at varying offsets:

| Exact phone code address | Older DB matching code address | Why a single base delta fails |
| --- | --- | --- |
| `0x8174c634` (dial) | `0x208e663c` | Eight bytes beyond the predicted `0x208e6634` |
| `0x81195fcc` (native SMS) | `0x2032fd50` | Different displacement in this region |

The scratch ELF `/mnt/data/agent-scratch/itel-mocor/kernel-exact.elf` contains
only the phone dump payload, mapped at `0x80e66000`. Its IDA analysis completed;
all kernel functions below were inspected in this exact image. To reproduce
without that scratch file, load the raw kernel dump at `0x80e65e00` and treat
the header as data. The User analysis ELF at
`/mnt/data/agent-scratch/itel-mocor/user-analysis.elf` was compared byte for byte
with the complete User dump payload and matches.

## Verified entry points and limits

User imports have the ARM bytes `04 f0 1f e5` (`ldr pc,[pc,#-4]`) followed by
the absolute kernel pointer. The kernel pointers below include the Thumb bit;
clear bit zero when locating their instruction bytes.

| Operation | User import veneer | Exact kernel pointer | Observed argument shape |
| --- | --- | --- | --- |
| Originate call | `0x880d9c20` | `0x8174c635` | Nine machine-word arguments; partial semantics below |
| Answer call | `0x880da008` | `0x8174ce43` | `(sim, call_id)` |
| Release call | `0x880da0a8` | `0x8174ce89` | `(sim, call_id, cause)`; stock also passes an unused fourth zero |
| Read cached SMSC | `0x880d9aa4` | `0x81195f89` | `(sim, address180_out)` |
| Send encoded SMS TPDU | `0x8838a9f4` | `0x8119662d` | `(sim, encoded_smsc, tpdu254, opaque_flag)` |
| Send native SMS structure | `0x8838b98c` | `0x81195fcd` | `(sim, native_sms576, storage, arg4, arg5)` |

These functions use existing per-SIM globals, allocations and queued modem
requests. Address validation alone cannot make them safe before MOCOR starts.
The observed ordinary User paths select SIM indices zero or one; the complete
multi-system enum is not recovered.

Answer disassembly at `0x8174ce42` rejects `call_id >= 7`, allocates 152 bytes,
writes the call ID at request offset 8, queues request `8196 / 0x2004`, and
returns zero after queueing or one on failure. The stock call site is
`0x880e16c2` in `0x880e1678`, whose trace names `CC_ConnectCallReq`.

Release at `0x8174ce88` checks the same call ID bound, allocates 340 bytes,
stores the cause at offset 12, and queues `8197 / 0x2005`. Stock active-call
release at `0x880e1966` uses cause 16 for its ordinary path; other states use
other causes. The native return is zero after queueing. Neither return means
the network has completed the requested action.

The dial call site `0x880e051a` in `0x880e00b8` supplies:

```
(sim, call_type, address180_number, optional_subaddress32,
 arg5, 0, arg7, arg8, 0)
```

The ordinary stock path uses `call_type = 0`; emergency/special paths use other
values. Do not name the remaining arguments CLIR or emergency flags in a
binding yet: their complete semantics remain unresolved. The kernel copies
`arg5` to its internal request at offset 240. Helper `0x8174bb82` creates a
436-byte request and queues `8194 / 0x2002`. The dialer can change the supplied
number buffer. Stock User code checks a zero/nonzero return, but Hex-Rays
currently emits `void` because the function shares an epilogue. The exact
assembly at `0x8174c254` restores the stack and branches to `0x8174bcaa`;
resolve all success and failure paths before declaring a callable prototype.

## Address buffers are not interchangeable

The native number/SMSC buffer copied by stock code is 180 bytes:

| Offset | Width | Verified interpretation |
| --- | --- | --- |
| 0 | `u32` | Number type; stock ASCII conversion sets 1 for a leading `+`, otherwise 0 |
| 4 | `u32` | Numbering plan; ordinary stock dial sets 1 |
| 8 | `u16` | Number of BCD bytes; ordinary dial rejects more than 20 |
| 10 | 6 bytes | Unresolved/reserved in observed buffer |
| 16 | 164 bytes | Address payload; ordinary phone-number BCD uses its first 20 bytes |

This is a verified partial layout, not a complete SDK type. User conversion
`0x88b2d280` and its caller `0x880e00b8` establish the number fields. Exact
kernel helper `0x810277a8`, called by the SMSC getter, writes the same offsets
and clamps cached SMSC BCD length to ten bytes. The getter returns zero when
SMSC is present, or `1048584 / 0x100008` when absent.

The encoded SMS API instead expects a separate SMSC representation: `u16`
length at offset 0, TON/NPI at offset 2, and BCD digits at offset 3. Length
includes TON/NPI. Stock `0x884520e0` constructs the byte as
`0x80 | (type << 4) | plan` and calls the import at `0x88452314`.
The kernel rejects `length - 1 >= 12`. Passing the 180-byte native structure
directly to the encoded API would be wrong.

TPDU input has a `u16` byte length followed by TPDU bytes. The normal kernel
path asserts length at most 251 and copies **254 bytes including the length**,
so the entire 254-byte input must be readable regardless of actual payload
length. Stock uses a zeroed 256-byte local. Argument four is narrowed to a
byte in the internal request; its meaning has not yet been established. The
kernel also has an alternate path which converts the TPDU to a 576-byte
native SMS. Full alternate-path limits need review before implementation.

The native-SMS send function reads a 576-byte structure. Its destination
address starts at offset 20, and its SMSC flag/address are at offsets
200/204. It may fill the SMSC itself. The complete encoding, ownership and
structure contract remain unresolved. Both send forms are asynchronous;
zero means immediate acceptance, not message delivery.

## SMS events identified in the stock dispatcher

`0x88b58d96` switches on event IDs and prints diagnostic strings which identify
these cases unambiguously:

| Event | Name | Stock handler | Trace string |
| --- | --- | --- | --- |
| `41413 / 0xa1c5` | `APP_MN_SEND_SMS_CNF` | `0x88b5c3ec` | `0x88b58fbc` |
| `41414 / 0xa1c6` | `APP_MN_WRITE_SMS_CNF` | — | `0x88b59054` |
| `41416 / 0xa1c8` | `APP_MN_SMS_IND` | `0x88ae99ac` | `0x88b58fe0` |
| `41417 / 0xa1c9` | `APP_MN_SMS_STATUS_REPORT_IND` | `0x88ae9d00` | `0x88b59000` |

Incoming SMS is **41416**. A preliminary investigation message incorrectly
called 41414 incoming SMS; the exact dispatcher proves that 41414 is the
storage-write confirmation.

The send-confirmation handler reads a `u32` result at indication offset 16
and a SIM/system index at offset 24, treating result zero as successful send
confirmation. This is distinct from the delivery-report event. Indication
ownership, minimum lengths, acknowledgement and receive-body decoding are not
yet recovered. Do not consume or free an indication before the stock handler
has processed it. Incoming-call/connected/released event layouts also remain
to be decoded.

## Packet-data leads, not working 4G

Stock User function `0x88ab9244` traces `MMIPDP_ActiveInternalPdp` and calls:

| Trace/API spelling | User veneer | Exact kernel pointer |
| --- | --- | --- |
| `MNGPRS_SetInteralPdpContextEx` | `0x8838bd64` | `0x815df839` |
| `MNGPRS_SetPdpContextPcoCipherEx` | `0x8838bd74` | `0x815e138d` |

The first trace uses `Interal`, exactly as stock spells it. The caller selects
`IP`, `IPV6` or `IPV4V6` and passes APN data from `link_info + 215`. The exact
kernel validates context IDs 1 through 11, limits the APN to 100 characters,
and queues request `8309 / 0x2075`. The PCO helper checks non-null strings of
at most 64 characters. These are configuration leads. The many stack
arguments in the first function and a fifth caller argument omitted by the
second function's current decompilation need ABI work.

No current-RAT/LTE enum, signal/operator query, LTE network-mode setter, PDP
activation sequence, data-interface binding or successful IP transaction has
been verified. Finding PDP configuration does not establish LTE registration
or usable internet.

## Safe integration plan and remaining prerequisites

The approach is to reuse the stock libraries already driving the modem:
WeaverOS supplies the UI and a narrow adapter, while stock MOCOR continues to
manage the radio, SIM, calls, SMS, audio and packet-data services. This is not
a replacement modem stack or an SDK port into the bare-metal image.

1. Prove a reversible RAM-loading path into an already initialized stock
   runtime. The current fpdoom RAM boot does not retain that runtime. Loading
   a stock kernel image is also insufficient without scatter initialization,
   task setup, firmware services and the stock MMI initialization sequence.
   No such runtime-loading path has been demonstrated here.
2. Preserve stock `T_P_APP` dispatch and service registrations. Investigate a
   bounded idle-window overlay/render hook, returning to the original stock
   handler. Replacing the whole MMI task risks dropping initialization and
   the asynchronous call/SMS events it owns. The overlay hook is a plan,
   not a verified deployable loader.
3. Complete the ABI, event ownership and audio-routing work; marshal commands
   onto the established MMI thread. Validate exact firmware hashes and entry
   bytes, then perform read-only registration/SIM queries before initiating
   any operation. Unknown or uninitialized state must report unavailable.
4. Verify one expected dial/send operation and its real asynchronous result;
   add receive handling while leaving stock processing alive. Treat accepted,
   connected, sent and delivered as separate states. Only then connect the
   shell's `Platform` methods.
5. Decode registration/RAT and packet-data APIs separately, then test APN
   activation and real network traffic. Do not label a bearer 4G based on a
   selected setting or successful context configuration.

All deployment remains RAM-only. BOOT0, BOOT1, KernelImg and other partitions
must not be written as part of this work. Parent-agent coordination owns
phone/USB tests and commits; this evidence change itself contains no build
or deployment step.
