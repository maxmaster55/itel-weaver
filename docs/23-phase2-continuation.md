# Phase 2 continuation: calls and texts

## Calls review (2026-11-07)

The owner reports hosted image `edc9189b` works. This establishes the hosted
shell baseline, not successful modem calls or SMS.

Recovered Claude calls-agent transcript:
`/home/maxmaster/.claude/projects/-mnt-data-proj-itel/c708d997-bc4b-4d2c-bd53-30ad32b05028/subagents/agent-a3218010d032926d6.jsonl`.
The agent performed static disassembly and attempted host tests, but was
interrupted before producing an implementation. Only the helper scripts in
`/mnt/data/agent-scratch/phase2/calls/` survive. Older proposals in
`/mnt/data/agent-scratch/phase/calls/` are evidence to review, not completed work.

Current `host.c` passes modem signals through to stock after WeaverOS observes
them. Preserve this: stock owns call slots, codecs and modem state. The older
notes saying call hooks are unreachable describe the previous glue host.

The continuation stops setting Active immediately on an answer request and
Idle immediately on a hangup request. The incoming screen displays Answering
until an Active indication arrives; elapsed time starts then. A failed hangup
request keeps the screen open. Speaker switching now returns unavailable:
downlink mute is not a loudspeaker route.

Verification: three targeted shell call tests pass, including an incoming
answer that remains pending, connects later, or ends before connecting.
The pending screen was rendered directly and inspected at
`/mnt/data/agent-scratch/calls-answering.png`: Answering and Connecting fit;
there is no running call timer. No phone calls, messages or hardware actions
were performed for this review.

## ABI limits requiring verification

`docs/17-mocor-services.md` labels several entries verified more strongly than
older audit evidence supports. Fresh disassembly of the phone's backup confirms:

- `0x880e1d24` (Thumb callable address `0x880e1d25`) consumes eight arguments
  and returns a value in r0. The current C signature declares void. Its
  validation path at `0x880e1d64` returns 0, a blocked-state path at
  `0x880e1e36` returns 1, and the normal path returns the result of
  `0x880e07d4`. Exact success semantics and arguments 4–8 remain unverified.
- `0x880e6190` (`...6191` callable) also returns r0; the current void answer
  signature discards it. Its ringing-state branch calls `0x880e1678` and
  then returns through the value-1 path. Returning from this wrapper does
  not establish that the network connected speech.
- `0x880e5506` (`...5507` callable) forwards cause and the selected stock
  call slot to `0x880e184a`. The Rust wrapper currently assumes return 0
  means success; this convention still needs static and device confirmation.
- `0x880e24ba` (`...24bb` callable) returns the selected call slot's state:
  index byte +5, maximum seven slots, stride 880, state u32 +1204.
  It is a promising state query, but its enum and lifecycle must be mapped
  before binding it. `0x880ddba0` instead accepts a state selector and
  returns a boolean; it is not a direct enum getter.
- The stock dispatcher explicitly compares 41317 and reads incoming SIM at
  +116 and call type at +120; call-start handling reads SIM +200 and IP
  flag +208. Confirm every remaining signal-to-handler association and
  payload minimum length from actual branch destinations before treating
  the whole contiguous range as a verified event ABI.

Before claiming reliable calls: finish return/prototype and signal mapping
against the exact backed-up firmware, verify number length/type encoding and
SIM selection, correlate connect/release signals with stock state, then have
the owner exercise incoming/answer, outgoing, rejection and both remote/local
hangup. Keep stock signal dispatch and call-audio handling intact. DTMF and
speaker routing remain unsupported until their APIs are proved. Software tests
establish UI/request behavior only; they cannot prove modem or audio operation.

## SMS recovery and reusable codecs

Claude's SMS worktree `agent-a76cf6efc14c95f48` contains unfinished changes to
`lib.rs` and `services.rs`. Do not merge them wholesale: they reference
`wos_mmi_send_sms` without a production C definition, assume packed GSM7 is
accepted by the high-level MMI sender, and do not wire the Platform sender or
incoming message content. The claimed supporting findings file was absent.
Buffer ownership, native payload encoding, asynchronous success/failure and
stock contacts access still need verification against the phone backup.

Recovered and reviewed the pure text codec independently as
`os/userimg/src/sms_codec.rs`. It provides GSM7 packing/unpacking, the default
extension table and UTF-16BE, with nine passing tests. UTF-16 surrogate support
in this codec is **not** proof of UCS2/stock SMS support. Multipart messages,
UDH fill bits, national shift tables, native sending and delivery confirmation
are not implemented by this module. The GSM table reference is linked in its
source. No new firmware addresses were introduced.

Host-only regression command (no device allocator/imports):

```sh
~/.local/bin/rustc --edition 2021 --test -C linker-features=-lld \
  os/userimg/tests/sms_codec.rs -o /mnt/data/agent-scratch/weaveros-sms-codec-test
/mnt/data/agent-scratch/weaveros-sms-codec-test
```
