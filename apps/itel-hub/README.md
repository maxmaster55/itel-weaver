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
