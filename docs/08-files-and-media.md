# Files and media in WeaverOS

Open Files in the launcher. OK opens a file or folder; `*` opens details.
Unknown and damaged files get an information screen: OK opens a hex preview
of the first 4 KiB; the left softkey tries a text preview.

| Kind | Current behavior |
| --- | --- |
| Text, Markdown, JSON, CSV, logs, source, XML, SVG source | Text reader; recognizes UTF-8 BOM, UTF-16 BOM and legacy 8-bit text |
| HTML | Readable text; scripts and styles omitted |
| PNG, JPEG, BMP, GIF, WebP, ICO, PNM, TGA, TIFF, QOI | Image viewer; first GIF frame; fit, zoom and pan |
| WAV, MP3, AAC/M4A, FLAC, Ogg/Vorbis, Opus, AMR, AIFF, WMA | Audio playback when the pinned decoder supports the file's codec |
| MP4, 3GP, AVI/MJPEG, MOV, MKV, WebM, MPEG, WMV, FLV | Video playback when the pinned decoder supports the file's codec |
| PDF | Extractable text from the first 50 pages; scans need OCR |
| DOCX, ODT/ODS/ODP, PPTX, EPUB; XLSX shared strings | Text preview; omits document formatting, images and numeric spreadsheet cells; e-book sections in filename order |
| vCard | Preview each number, import the selected contact; prevents exact duplicates |
| iCalendar | Event text preview; does not add events to the clock |
| ZIP, TAR | Read-only content listing; no extraction |
| Other, encrypted, legacy Office, MIDI, damaged files | Information and hex/text fallback |

Image keys: left softkey / 2 zooms in, 8 zooms out, arrows pan, OK fits.
Media opens paused: OK toggles playback, Left/Right seek five seconds,
Up/Down change media volume. Back closes the file and reaps its decoder.
Playback audio is included in the simulator's `session.wav`.

All viewers live in the shared no_std shell. The simulator supplies host
decoders through Platform: FFmpeg/FFprobe, Poppler and libarchive are
pinned in `flake.nix`. RAM mode reports that these decoders/audio/storage
are unavailable; real phone media still needs MOCOR integration.

Limits: 512 KiB text preview, 4 MiB native archive listing, 512 archive
entries, 256 contact numbers, 1024x1024 decoded images, 240x200 video at
10 fps. Audio/video stream through bounded buffers instead of loading
whole tracks or movies. Decoder processes have bounded output, probe
deadlines and read timeouts. The simulated SD card is a canonical path
boundary; paths and symlinks cannot open files outside it.

Build and try your own SD-card folder (third argument):

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
cd ..
nix develop .#kernel -c os/target/release/wp-sim \
  "wait:3600 ok 6 wait:700 snap:files" os/target/my-files /path/to/sdcard
```

Generate original fixtures and run real decoder tests:

```sh
nix develop .#kernel -c python3 os/sim/tests/make-files.py
nix develop .#kernel -c env RUSTFLAGS=-Clinker-features=-lld \
  /home/maxmaster/.local/bin/cargo test --manifest-path os/Cargo.toml \
  -p wp-sim real_file_decoders -- --ignored
```
