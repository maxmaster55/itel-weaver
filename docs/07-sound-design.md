# WeaverOS sounds

The shared `os/shell/src/sound.rs` renderer supplies five original ringtones
(Ember, Wire, Strata, Mote, Classic) and five shorter notification cues
(Spark, Ping, Orbit, Pixel, Chime). The styles range from warm arpeggios to
bright game-like signals. Stable tone indices preserve existing settings.

Settings > Sound > Ringtone / Message tone opens a picker. Up/Down selects,
Listen previews, OK saves, and Back cancels. Selection, saving, navigation
and sleep stop a preview. Silent mode and zero ring volume mute previews
and keypad tones. Alarms use alarm volume and ring even in silent mode;
Stop or Snooze ends playback. Only physical presses click, not key repeat.

The renderer streams 22,050 Hz signed 16-bit mono PCM with fixed-point
oscillators, short attack/release envelopes and a quiet echo. It allocates
nothing. Platforms implement asynchronous `play_sound` and `stop_sound`;
alarms repeat, other sounds finish after one phrase. A keypad voice can
mix with a preview or alert.

The simulator writes `session.wav` beside `session.gif`, including silence
so audio follows the script timeline. Export individual tones for listening:

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
./target/release/wp-sim --export-sounds target/sounds
```

RAM mode has no audio driver: Listen explains that audio is unavailable,
and alarms still show their visual alert. Speaker playback on the phone
and real incoming-message/call events still need MOCOR integration.
