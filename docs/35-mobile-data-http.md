# 34. Mobile data and HTTP(S) in WeaverOS

Status 2026-11-10: written, built, checked offline against the real stock
code. **Not device-tested.** Image and test list: project files
`weaveros-builds/README-internet.md`.

## Why this is in the build that keeps the stock kernel

The owner asked to "extract the internet and other drivers out of the main
OS". For the modem that is not possible, and it is worth being exact about
why. The IT9220 has no separate modem processor with its own firmware. The
whole 2G/3G/4G protocol stack (about 500 source files under `PS/`, layer-1
control, the RF drivers) is compiled into the stock **KernelImg** and runs as
ThreadX tasks on the one Cortex-A7 (docs/29). The DSPs only do signal
processing. TCP/IP, DNS, TLS and the HTTP client are in the stock UserImg and
sit on that kernel's tasks, timers and memory pools. There is no boundary to
cut along: "extracting" it means running the stock kernel.

So internet comes the way calls and SMS do (docs/31): the stock kernel stays
resident as the phone's radio firmware, and WeaverOS is the only thing on
screen and the only thing the keys reach. WeaverOS-only (docs/28) stays the
build without radio. Hardware that is plain SoC peripherals (audio codec,
vibrator, keypad light) can be ported bare-metal and is a separate job.

## What was found in the stock UserImg

Addresses are in `os/userimg/src/fw/it9220-ls2404-20240815.h`.

| Piece | Stock API | Template in the image |
|---|---|---|
| Data link | `MMIAPIPDP_Active(info)`, `MMIAPIPDP_Deactive(handler)`, answer by callback | sales client `0x882f0f3e`, callback `0x882f0e5c` |
| HTTP and HTTPS | DAPS `http2`: `HTTP_InitRequest`, `HTTP_GetRequest`, `HTTP_PostRequest`, `HTTP_HeaderResponse`, `HTTP_SslCertResponse`, `HTTP_CloseRequest` | TF upgrade client `0x8835fc20` (GET), sales client `0x882f1bc6` (POST) |
| Raw sockets, DNS | `sci_sock_*`, `sci_async_gethostbyname` | Puffin `pspi_socket.c` `0x8801cebc` |
| TLS | DAPS SSL (used by http2, has ECDHE) and mbedTLS 2.6.0 (Puffin: RSA/PSK only, weak entropy) | |

The HTTP client is used, not sockets plus our own TLS: it is what the stock
browser uses, and the stock browser already reaches the itel hub on Render
over https from this phone (phone-request issue #24 was filed that way).

### The request life cycle

All in T_P_APP. The client answers with signals to the calling task; host.c
shows every P_APP signal to `wos_net_signal` before stock.

1. `MMIAPIPDP_Active` with a 0x6c-byte info block filled exactly like the
   sales client: `+0` app handler, `+4` APN (from the SIM's link setting
   `0x88393dbc(sim, 0)` at `+0xd7`), `+0x10` SIM, `+0x54 = 3`, `+0x5c`
   callback, `+0x64 = 2`. The callback gets a message with `+0xc` id
   (2 = ACTIVE_CNF, 5 = DEACTIVE_IND), `+0x14` result, `+4` net id.
2. `HTTP_InitRequest(module, param, init)`, init `+0x18` = net id.
   `INIT_CNF` (0xAD12) echoes module and param and brings the context id.
   The param carries a per-request number, so a late answer to a cancelled
   request is never taken for the next one.
3. `HTTP_GetRequest` (param `+0` URL, `+4` accept, `+8` charset, `+0xc`
   language, `+0x10 = 2`, `+0x14` user agent, `+0x40 = 1` "into a buffer")
   or `HTTP_PostRequest` (same head, `+0x44c` content type, `+0x450` body,
   `+0x454` length, `+0x458 = 1`). Stock deep-copies the block.
4. `HEADER_IND` (0xAD1D, `+0x1c` status). A POST has no preset transfer
   style, so it is answered with `HTTP_HeaderResponse(..., 1, 0, 0)` as the
   sales client does; a GET with style 1 needs no answer (http_hsm.c
   `0x88611404`).
5. `DATA_IND` (0xAD1F): data inside the signal at `+0x28`, pointer `+0x1c`,
   length `+0x20`. Copied out at once; the loop frees the signal.
6. `GET_CNF` / `POST_CNF` end it, `ERROR_IND` (0xAD1A, `+0x1c` code) fails
   it. Then `HTTP_CloseRequest`; the next request waits for `CLOSE_CNF`.
7. `SSL_CERT_UNTRUST_IND` (0xAD2C): the phone cannot verify the server's
   certificate. Refused unless the caller set `trust_any_cert`; when it did,
   the answer is flagged `untrusted`. The Internet screen asks first.

## What the shell gets

`Platform` (os/shell/src/platform.rs):

```rust
fn net_link(&self) -> NetLink;            // Unavailable | Off | Connecting | Online | Failed(why)
fn net_connect(&mut self) -> bool;
fn net_disconnect(&mut self);
fn http_start(&mut self, req: &HttpRequest) -> bool;   // HttpRequest::get(url) / ::post(url, type, body)
fn http_poll(&mut self) -> HttpState;     // Idle | Busy(bytes) | Done(HttpAnswer) | Failed(words)
fn http_cancel(&mut self);
```

One request at a time, nothing blocks, poll from `Screen::tick`. Limits for
now: no custom request headers (put tokens in the URL or the body), answer
kept up to 192 KB, POST body up to 64 KB, redirects are whatever stock does.

Builds: hosted = real (net.c). WeaverOS-only and the other images =
`Unavailable`, and the UI says "not in this build". Simulator: off by
default; `WOS_SIM_NET=1` runs requests through the host's `curl`, so the
Agent and other online screens can be developed on the desktop.

Settings > Internet is the test screen: link on/off, a plain-http test
(`http://example.com/`) and an https test (the itel hub).

## Checks

- `python3 src/re/fw_map_check.py --userimg user.bin`: every new address is
  a function entry in the phone's image.
- `python3 -I src/re/userimg_net_emu.py user-host.bin host.elf`: our compiled
  net.c runs in Unicorn and calls the **real** stock `HTTP_*` functions; the
  answers are built by the real stock sender functions (http_signal.c) and
  fed back. 33 checks: the request signals stock builds contain our URL,
  content type and body, the layouts we read are the ones stock writes,
  timeouts, cancel, late signals, certificate handling.
- `userimg_align_check.py --own-lcd --no-mem-hook`: no unaligned access.
- Shell tests for the screen logic (`cargo test -p wp-shell`).

Not provable offline: that the PDP manager brings the link up when called
from our hook, name lookup, TCP, TLS. That is the device test.

## Open

- Device test (README-internet.md).
- Custom headers (`extern_header` in the request block, offsets not mapped).
- The Agent screen is the voice-agents thread's; it can use this API as is.
- Audio out, microphone, vibrator, keypad light bare-metal in WeaverOS-only:
  first notes in project memory (VBC `0x40020000`, SC2720 codec over ADI).
