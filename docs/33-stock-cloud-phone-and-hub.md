# 33. Stock Cloud Phone, stock menu shortcuts and the itel hub (2026-11-10)

The owner asked to "add more options to the stock OS cloud phone feature".
This page records what the stock firmware actually has and what was built.
All addresses are for the phone's own UserImg (sha256 `efb33902...e8cf`,
file offset 0 = `0x88000000`).

## What "Cloud Phone" is

The stock main-menu item "Cloud Phone" (menu id `0xb0`, text `0x400005de`,
icon `0x400002b7`, handler `0x88abae27` -> `0x882f5130`) is CloudMosa's
**Cloud Phone** client (Puffin, codename *lycoris*, MMI dir `puffin_spi`).
It is a thin client: apps are web pages rendered on CloudMosa servers
(`lycoris-prod-v02.puffin.com`) and streamed to the phone. So:

- There is no app list in the firmware to extend. The catalogue is server side.
- `0x882f4348` (start) takes no URL; the client cannot be told to open a
  given app from the firmware without reversing its protocol.
- Client settings come from `_puffin_.cfg`, `_network_.cfg` (use_wifi,
  data_sim_card) and `_settings_.cfg` (homepage cache). The folder is not
  pinned down yet.
- The supported way to add your own apps is Cloud Phone **Developer Mode**:
  Cloud Phone > left soft key (Settings) > About > press left soft key 7
  times > Yes, then add the IMEI at https://www.cloudphone.tech/my. Any web
  app registered there appears on the Cloud Phone home with a wrench icon.
  (developer.cloudfone.com/docs/guides/developer-tools/)

## Stock main menu table

`0x881c4890`, 23 entries of 24 bytes: `{u32 menu_id, u32 text_res,
u32 icon_res, u32 icon2_res, fn handler, u32 0}`. Labels and icons are
resource ids in the **MMIRes** partition, which `itel-flash` does not write,
so labels cannot be changed by a UserImg patch.

## Browser shortcuts (what the hub patch uses)

`0x8805c5d0(index)` opens the stock (Dorado WAP) browser with
`urls[index]`, `urls` = `0x881b27d4` (23 `const char *`). The browser entry
is `0x88a8fa5a(param)`, URL pointer at `param+0x14`.

`0x8805c5d0` is only called with 0x13..0x16 (from the menu-group-0x86 item
handler `0x8805c6e4` and from `0x8805ce92`); 0x15/0x16 build their URL with
`0x88a8fd10` instead of the table. Live slots:

| Menu item | URL slot | Stock URL |
|---|---|---|
| `0xa1` (text `0x400005a0`) | 0x13 | `http://transsion.mobi/itel_warranty/index.html` |
| `0xa2` (text `0x4000059f`) | 0x14 | `http://carlcare.afmobitek.com` |

Slots 0..0x12 (old China portal links and m.facebook.com) are never read.
`src/re/stock_hub_plan.py URL` writes the new URL over the dead strings of
slots 0..4 (168 bytes at `0x88cbe704`) and points slots 0x13 and 0x14 at
it: two 4-byte pointer changes plus the string. Build with
`src/re/userimg_image.py build`.

Which visible menu items carry ids 0xa1/0xa2 is inferred (Carlcare and
e-warranty); the owner confirms on the phone.

## The itel hub (apps/itel-hub)

One small site, no JavaScript, made for the stock browser and also usable
from Cloud Phone: AI chat, a web launcher that fetches and simplifies
modern pages server side (numbered links, search forms, 3.5 KB pages,
bookmarks), notes, to-do, calculator, unit and currency converter, weather
(Open-Meteo), news (RSS/Atom) and YouTube (yt-dlp + bundled ffmpeg; output
3GP MPEG-4 part 2 at most 240x180 15 fps + AAC mono, or MP3; the stock
firmware has mpeg4/H.263, H.264 and AAC decoders: `mpeg4_dec.c`,
`h264_dec.c`, `aac_dec.c`). Deploy with the root `render.yaml`.
See `apps/itel-hub/README.md`.

Open risks: the stock browser's HTTPS support with modern certificates is
untested on the phone (Render is HTTPS only; Fly.io can serve plain HTTP).
