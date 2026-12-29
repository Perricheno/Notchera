<p align="center"><img src="assets/logo/notchera-256.png" width="128" alt="Notchera logo"></p>

<h1 align="center">Notchera</h1>

<p align="center">A living notch for Windows. Free and open source.<br>
<a href="README.ru.md">Русский</a></p>

Notchera is a small black island at the top of your screen. While it rests it shows the time or what is playing; hover it and it opens into pages. It needs no account.

## Features

- **Music with lyrics.** What plays on your PC, with cover art, controls and time-synced lyrics. Romaji under Japanese, Korean and Chinese lines. A soft live light in the album's colours: Glow, Waves or Off.
- **One-time codes.** Sign-in codes from new Gmail messages show on the island, ready to copy. You add your address and an app password in Settings.
- **Coding agents.** What Claude Code and Codex used and have left, who is working right now, and what each agent reads, edits or runs, live.
- **Code today.** Today's commits, pushes, pulls and changed lines on the closed island, with a short animation for each.
- **Dictation.** Speak in any app and the words are typed for you, recognised on your PC.
- **Control centre.** Wi-Fi, Bluetooth, volume, microphone, brightness, dark theme, keep awake, and one-tap actions such as screenshot, lock and sleep.
- **Terminal.** PowerShell inside the island, with a button that starts [Claude Code](https://docs.claude.com/en/docs/claude-code) if it is installed. Start any other command-line shell or program from the prompt.
- **Screen time.** How long the PC and each app were used, today and over the last seven days.
- **File shelf.** Drop files on the island and drag them out later. A phone on the same network can send files to it by scanning a QR code, and one folder can be shared with the iPhone's Files app.
- **Profile card.** Your contacts and links with a QR code to show others.
- **Tasks.** A quick to-do list.
- **Focus timer.** Pomodoro with work and break phases.
- **System stats.** CPU, GPU, memory, drives, network and power, and the apps using them. An add-on you switch on.
- **Arrow keys and touch.** Left and Right step through pages while the island is open under the pointer. On a touchscreen: tap, long press, swipe between pages, swipe down to open.
- **Appearance.** Classic, Glass, Pill and Diorama themes, and a choice of what the resting island shows.

The **+** tab has more add-ons, among them a teleprompter, a meeting recorder, caffeine tracking, sun and weather, AI coding plan usage and a video downloader. Each stays off until you switch it on.

## Install

Windows 10 or 11, 64-bit. Published builds are on the [Releases page](https://github.com/Perricheno/Notchera/releases), with SHA-256 sums in `SHA256SUMS.txt`. The builds are not code-signed, so Windows SmartScreen may ask before it runs them. Notchera does not update itself.

## Build from source

You need [Rust](https://rustup.rs) (stable, MSVC toolchain) and the Visual Studio C++ Build Tools with a Windows SDK.

```powershell
git clone https://github.com/Perricheno/Notchera.git
cd Notchera
cargo build --release
.\target\release\notchera.exe
```

Tests: `cargo test --workspace --release`. The self-test draws every screen and checks it: `.\target\release\notchera.exe --selftest selftest-out`.

The installer is built with [Inno Setup](https://jrsoftware.org/isinfo.php) 6.5 or later: `iscc installer\notchera.iss`.

## Add your own page

A page is a small Rust module with a height and a draw function. See [docs/ADDING_A_PAGE.md](docs/ADDING_A_PAGE.md). How the app is put together: [ARCHITECTURE.md](ARCHITECTURE.md).

## Privacy

Notchera has no account, ads, analytics or tracking.

**Stored on your PC**

- `%APPDATA%\Notchera\`: settings, tasks, focus count, the shelf's list of files, screen time (program names and paths, no window titles) and what add-ons record.
- `%LOCALAPPDATA%\Notchera\`: the log (it can name songs that were looked up), the lyrics cache, downloaded add-on files, and any tokens or keys you add, sealed for your Windows account.
- Files received from a phone go to `Downloads\Notchera`, meeting recordings to `Documents\Notchera\Meetings`.

**What goes over the network**

- **Lyrics:** while synced lyrics are on, the song's title, artist, album and length go to [LRCLIB](https://lrclib.net). Switch them off to stop.
- **Apple Music lyrics:** only if you add your Apple Music token; it is sent to Apple.
- **One-time codes:** only if you add a Gmail account, Notchera keeps a connection to Gmail's mail server (IMAP) while the PC is awake and unlocked. It reads new mail without marking, moving or deleting it. The app password is stored sealed for your Windows account.
- **Phone drop:** a web page on your local network, only while its panel is open.
- **iPhone folder:** only while you share a folder; it is reachable through the PC's own Wi-Fi and wired connections.
- **Calendar link:** only if you add one; Notchera asks that address for your events.
- **Dictation:** speech is recognised on your PC. Its model is downloaded from [Hugging Face](https://huggingface.co/TelegramMessenger/TinyASR) when you switch it on.
- **Add-ons:** their files are downloaded from GitHub. Japanese readings switches itself on the first time a Japanese song needs it; you can switch it off.
- **Sun & weather:** nothing is sent until you choose a place or allow location. Then the place, rounded to about 10 km, goes to [Open-Meteo](https://open-meteo.com) for the forecast (weather data by Open-Meteo.com, CC BY 4.0), what you type in the place search goes to Open-Meteo's search, and the name of your location is looked up in files on GitHub. Sunrise, sunset and the moon are worked out on your PC.
- **Code today:** reads the files Git keeps in your projects and asks the Git on your PC to count lines. It changes nothing in them and nothing leaves the PC ([details](docs/code-today.md)).
- **AI usage:** reads each service's sign-in on your PC and asks that service only ([details](docs/ai-usage.md)).
- **Downloader:** contacts the site of the link you paste.
- **Terminal:** whatever you run in it does what it does.

## Licence

[MIT](LICENSE). Third-party parts keep their own terms: [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

Based on Oyenza Studio by its author, MIT.
