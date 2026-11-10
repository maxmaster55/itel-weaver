# itel hub

One tiny website with everything the stock itel IT9220 browser can't do on
its own. No JavaScript, no cookies, pages of a few KB, number keys jump
around (0 always goes Home).

1. AI chat (Claude by default, or ChatGPT)
2. Web: type an address or a search. The server opens the page and sends
   back a simple text version with working links, search boxes and
   bookmarks. Long pages are split; 7 and 9 go back and forward.
3. Notes
4. To-do list
5. Calculator (`12x3+4`, `2^8`, `sqrt(2)`, `15%`)
6. Converter: units (km mi kg lb C F feddan ...) and currencies (USD EGP ...)
7. Weather for any city (4 days)
8. News from RSS feeds (BBC, Al Jazeera, BBC Arabic, Hacker News; add your own)
9. YouTube: search, then get a small video (3GP, 240 px wide) or MP3 that the
   phone's own player can play. The server converts it; a few-minute clip is
   ready in about a minute or two on the free plan (the page refreshes itself).

\* Request a feature: type what you want; it becomes a GitHub issue
   (label `phone-request`) that Claude can pick up. The page shows whether
   each request is open, answered or done.

It replaces the older itel-chat server (same chat, same settings).

## Put it online (free, Render)

1. Render.com > New > Blueprint > pick the `itel-weaver` repository. It
   finds `render.yaml` at the top of the repo.
2. Fill in `APP_PASSWORD` and `ANTHROPIC_API_KEY`. Leave `GIST_ID` and
   `GITHUB_TOKEN` empty for now (see below).
3. When it is live you get an address like `https://itel-hub-xxxx.onrender.com`.

The free plan sleeps after 15 minutes; the first visit then takes about a
minute. Its disk is wiped when it sleeps, so to keep notes, to-dos,
bookmarks and feeds:

- create a **secret** gist at https://gist.github.com with one file
  `hub.json` containing `{}`; its id is the last part of the gist address;
- create a token at https://github.com/settings/tokens?type=beta with
  only the "Gists: read and write" permission;
- set `GIST_ID` and `GITHUB_TOKEN` in the Render dashboard.

If the phone can't open the `https://` address, deploy on Fly.io with
`force_https = false` instead (see the old itel-chat README).

## Feature requests from the phone

Set on Render:
- `FEATURE_REPO` = `maxmaster55/itel-weaver`
- `GITHUB_TOKEN` = a fine-grained token (https://github.com/settings/tokens?type=beta)
  with access to that repository and **Issues: Read and write** (add
  **Gists: Read and write** too if you use `GIST_ID`).

Until both are set, requests are kept on the hub and can be sent later.

## Build WeaverOS apps by voice (`/build`, key #)

Say or type an app ("a quiz about capitals", "a pomodoro timer") on the
Build page. On a phone or computer browser with speech recognition
(Chrome, Edge, Safari) a **Speak** button appears; the phone's stock
browser can type instead. Claude writes the app in Weave (the WeaverOS app
language, `weave_spec.md`), `weave.py` compiles and test-runs it the way
the phone will, and errors go back to Claude to fix (up to 4 tries). A
working app gets a **Download** link: copy the `.wapp` file into the `apps`
folder on the phone's SD card and open Apps. "Change it" rebuilds an app
from a new request.

Uses the same `ANTHROPIC_API_KEY`; `BUILD_MODEL` picks another model for
building (default: `ANTHROPIC_MODEL`). The phone's Agent screen (hosted
build, with mobile data) uses the API: `POST /api/login` (`p`=password)
returns `{"s"}`, the key it keeps; `POST /api/build` (`t`=request, `s`=key)
returns `{"id"}`; `GET /api/app?id=N&s=...` returns the status and the
code. A missing or wrong key gets 401 with JSON.

Check an app by hand: `python3 weave.py some.wapp`.

## YouTube notes

- Limits: videos up to 20 minutes, audio up to 90 (`YT_MAX_VIDEO_MIN`,
  `YT_MAX_AUDIO_MIN`). Files are kept in a 400 MB cache (`YT_CACHE_MB`).
- YouTube sometimes blocks cloud servers ("confirm you're not a bot"). Then
  export your YouTube cookies from a logged-in browser as `cookies.txt`
  (e.g. the "Get cookies.txt LOCALLY" extension) and paste the whole file
  into a `YT_COOKIES` environment variable on Render. Use a spare Google
  account for this.
- If YouTube changes something and search stops working, redeploy on Render
  (Manual Deploy > Clear build cache & deploy) to get the newest yt-dlp.
- Saving YouTube videos is against YouTube's terms; keep it to personal use.

## Put it in the stock menu

The stock OS has two menu shortcuts that just open a web address (the
Carlcare and e-warranty items). A patched `user.bin` makes both open the
hub instead. Labels stay the same (they live in a partition we don't flash).

    python3 src/re/stock_hub_plan.py https://YOUR-ADDRESS/ > plan.json
    python3 src/re/userimg_image.py build plan.json user-hub.bin
    ./itel-flash-linux user-hub.bin
    ./itel-flash-linux --restore user.bin      # back to stock any time

Tip: `https://YOUR-ADDRESS/?s=KEY` skips the password. The key is shown in
every link after you log in once.

## Cloud Phone

The same address works in Cloud Phone via Developer Mode (Cloud Phone >
Settings > About, press the left soft key 7 times; add your IMEI at
https://www.cloudphone.tech/my, then register the address as a widget).

## Run on your computer

    pip install -r requirements.txt
    APP_PASSWORD=secret ANTHROPIC_API_KEY=sk-ant-... python app.py
    python3 -m unittest test_hub         # offline tests

Settings: `APP_PASSWORD`, `PROVIDER` (anthropic/openai), `ANTHROPIC_API_KEY`,
`ANTHROPIC_MODEL`, `OPENAI_API_KEY`, `OPENAI_MODEL`, `MAX_TURNS`, `DATA_DIR`,
`GIST_ID`, `GITHUB_TOKEN`, `PORT`.

## Voice typing for the phone (`/api/dictate`)

The WeaverOS Agent screen records the microphone (hold `#`) and posts the
AMR recording to `/api/dictate?s=<key>`. The hub converts it with the bundled
ffmpeg and sends it to an OpenAI-compatible transcription service. Set
`STT_API_KEY` (or `OPENAI_API_KEY`); optional `STT_BASE_URL` and `STT_MODEL`
(default `whisper-1`). Without a key the phone is told that speech-to-text is
not set up. The chat and app builder keep using `PROVIDER` as before.
