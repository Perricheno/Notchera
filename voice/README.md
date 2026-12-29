# notchera-voice

The speech recognizer behind Notchera's dictation: a small program that reads
16 kHz audio on stdin and writes the recognized text to stdout. Everything runs
on this PC. It opens no microphone, no file but the models it is given, and no
network connection.

## Licence

This folder is under the **GNU GPL, version 3 or later** (`LICENSE`), because it
is built from [tinyasr](https://github.com/dkaraush/tinyasr) (`tinyasr/`,
`tinyasr/UPSTREAM.md`), which is GPL-3.0-or-later. The rest of the Notchera
repository is MIT.

The two stay separate programs: `notchera.exe` does not link any of this, builds
and runs without it, and only starts `notchera-voice.exe` as a child process and
exchanges the messages below with it. Whoever ships `notchera-voice.exe` must
offer its source (this folder) under the GPL.

The models are not part of this repository; Notchera downloads them from
https://huggingface.co/TelegramMessenger/TinyASR (GPL-3.0, Silero VAD: MIT).

## Build

    cargo build --release        # in this folder

Put `target/release/notchera-voice.exe` beside `notchera.exe`.

## Protocol, version 1

One JSON object per line in each direction, UTF-8. An `audio` line is followed
at once by exactly `bytes` bytes of audio: 16 kHz, mono, signed 16-bit
little-endian.

### To the helper

| Message | Meaning |
|---|---|
| `{"cmd":"load","asr":"<en-ru-uk.tzf.gz>","vad":"<silero_vad.onnx.gz>","lid":"<tinylid.bin.gz or empty>","threads":2}` | Load the models. |
| `{"cmd":"begin","lang":"auto","live":true}` | Start a recording. `lang`: a language of the pack, or `auto`. `live`: send `partial` as the audio comes; false for a finished recording (a file). |
| `{"cmd":"audio","bytes":3200}` + audio | More of it. |
| `{"cmd":"end"}` | It is over: run the full-context pass and answer `final`. |
| `{"cmd":"cancel"}` | Drop it; answered by `cancelled`. |
| `{"cmd":"quit"}` | Exit. Closing stdin does the same. |

### From the helper

| Message | Meaning |
|---|---|
| `{"event":"hello","protocol":1}` | Sent once at start. |
| `{"event":"loaded","langs":["en","ru","uk"],"ms":850}` | |
| `{"event":"partial","text":"...","progress":0.4}` | The whole text so far; it may still change. `progress` only for files. |
| `{"event":"final","text":"...","lang":"ru","audio_s":4.2,"ms":310}` | The full-context pass's text. |
| `{"event":"cancelled"}` | |
| `{"event":"error","message":"..."}` | The request failed; the helper stays usable. |
