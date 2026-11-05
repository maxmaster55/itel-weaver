# Calculator web app

A single-file, offline calculator for the itel IT9220 browser.

- No external libraries or network calls.
- ES5 JavaScript for older feature-phone browsers.
- Basic arithmetic, percent, sign toggle, backspace, and memory keys.
- Keyboard support for desktop testing.

## Run it on the phone

1. From this directory, start a local server:

   ```sh
   python3 -m http.server 8000
   ```

2. Find the computer's LAN IP address, for example `192.168.1.23`.
3. Connect the phone to the same Wi-Fi network (or use the phone's hotspot).
4. Open this URL in the phone's browser:

   ```text
   http://192.168.1.23:8000/index.html
   ```

The whole app is embedded in `index.html`, so after it loads it needs no
internet connection. If the browser supports saving local HTML files, it can
also be copied to an SD card and opened from there.
