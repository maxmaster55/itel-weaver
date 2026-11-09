# 32. Internet and a web browser: what exists (research, 2026-11-09)

Not a priority yet (owner, 2026-11-09). This page collects what was found
before writing any code. Nothing here has been tried on the phone.

## What the stock UserImg already has

Strings in the phone's own UserImg (`dump/backup-20261106-093440/user.bin`)
show a full data stack, all running in hosted mode (docs/31) because the
stock kernel and PS stay alive:

- PDP context set-up (`[socket] deactive pdp IND.`, `minimal_pdp_active_interval`).
- TCP/IP with DNS (`[tcpip] ... dns1/dns2`), BSD-like sockets (`sci_sock_send`,
  `sci_sock_recv`).
- TLS on top of the sockets (`internal_socket_tls_send_wrapper`).
- An HTTP client with auth and cache (`DAPS/source/http2/src/http_auth.c`,
  `http_cache_api.c`).
- A WAP/HTML browser: "Dorado WAP-Browser/1.0.0" (`mmibrowser_wintable.c`,
  `MMIBROWSER_*`).

So the radio-side work (attach, PDP, sockets) does not have to be written.
The WeaverOS-only boot (docs/28) has none of this and can never get it.

## Options, cheapest first

1. **Open the stock browser from WeaverOS.** A menu item hands the screen
   to stock (like the * + # hand-back) and opens the Dorado browser; on exit
   WeaverOS takes the screen again. Needs: the browser's entry function, and
   a clean "lend the screen to stock and take it back" (hand-back already
   restores stock's LCD registers since PR #19). Old WAP-era rendering;
   modern HTTPS sites may fail.
2. **WeaverOS's own text browser on stock sockets.** Rust, no_std: fetch over
   the stock HTTP client (or sockets + TLS), tokenise HTML, keep text,
   headings and links, reflow to 240 px, number the links for the keypad.
   Fits the RAM budget; works for text sites (news, Wikipedia, search
   results via lite pages). Needs the socket/HTTP API mapped (signatures from
   ATC/MMI callers, as was done for SMS).
3. **A rendering proxy for modern sites**, used together with option 2:
   - WRP, Web Rendering Proxy (tenox7): a headless Chrome on a server turns
     pages into simple HTML ("reader mode") or an image with a clickable map
     for old browsers. Its simple-HTML mode suits option 2 directly.
   - Browservice (ttalvitie): similar idea, page as images driven by a
     plain-HTML front end.
   - Commercial equivalents (Opera Mini style, CloudMosa Cloud Phone) do this
     server-side rendering on their own servers.
   The owner would need to run the proxy somewhere (a PC or small VPS).
4. **A full engine** (NetSurf, Dillo, the recent ESP32 HTML/CSS work): too
   big for this phone's RAM and CPU and needs a POSIX-ish port. Not worth it
   here.

## Suggested order

Option 1 first (small, shows whether data works on the SIM at all), then
option 2 with WRP's simple-HTML mode as an optional proxy for heavy sites.

## Sources

- WRP: https://virtuallyfun.com/2024/06/24/wrp-simple-html-reader-mode/
- Browservice: https://github.com/ttalvitie/browservice
- Cloud Phone: https://kaios.dev/2024/06/a-developers-introduction-to-cloudmosas-cloud-phone/
- ESP32 browser / HTML renderer: https://hackaday.com/2026/07/29/the-esp32-gets-a-web-browser/,
  https://hackaday.com/2022/03/18/render-html-and-css-on-an-esp32
- NetSurf / Dillo background: https://en.ubunlog.com/?p=27651,
  https://balug.sourceforge.net/soft/dillo/articulo.html
