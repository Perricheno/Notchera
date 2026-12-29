# Changelog

## Unreleased

- **Music of its own** (Windows): the Music page starts sound without a browser. **Discover**: full songs from the open catalogue [Audius](https://audius.co), trending by genre or searched, with likes kept on your PC. **Radio**: stations by mood, a search of the Radio Browser directory, favourites. **Sounds**: rain, thunder, sea, wind, forest, night, fireplace, fan, brown and white noise, made on the PC and mixed, with a sleep timer. **My music**: the files in a folder you pick or drop on the page. What plays shows in the closed island and answers the media keys, except the ambient sounds, which leave the keys to your music.
- **Script lines glide in every time.** A line no longer jumps into place after the page rested between lines.
- **Removed:** Japanese readings (the add-on, and romaji under Japanese lyrics). Japanese lines show as they are written, and the files the add-on had downloaded are deleted. Pronunciation under Korean and Chinese lines stays.
- **A real calendar on the Today tab** (Windows): a month grid with previous, next and Today, every day can be pressed, and the day shows on the right with its events. Open an event for its time, place, notes and calendar, with Join, Open link and Copy. Add your own events with no account: type "Dentist tomorrow 15:30" (or "завтра", "в пятницу") or use the editor; change them, delete with Undo, and be reminded. The CPU, memory and disk tiles left this tab (the System page has them).

## 0.1.1

- **Mini notices** (Windows): the closed island widens for about two seconds to say what just happened: something was copied (text, a picture, a link or files), a screenshot was saved, a download finished, a USB drive was connected, the keyboard layout or Caps Lock changed, or, once you switch it on, an app was opened. Each has its own switch in Settings, Pop-ups. Never what was copied, only its kind, and nothing for what password managers mark as private. Quiet over full-screen apps, and on Windows 11 while Do not disturb is on.
- **Fixed:** Code today could, rarely, show the last commit, push or pull twice.

## 0.1.0

First Notchera release. Notchera starts from Oyenza Studio (MIT) and changes this:

- **Profile page:** your own card to show others: a photo, your name and two short lines, a QR code for Telegram, WhatsApp, Instagram, your website and more, and your contacts, each copied by a tap. Show your contact card or your guest Wi-Fi as a code (the password is kept encrypted), copy the card as a picture or save it, or copy it all as text. Fill it in with the pencil by your name or in Settings. It all stays on this PC.
- **Sun & weather page** (an add-on): first light, sunrise, noon, sunset and last light on the day's arc with a countdown to the next, the moon, and a line with the weather; the next hours and seven days a click away (Open-Meteo). Times are on the place's own clock. Optional pop-ups 10 minutes ahead, at sunrise and sunset, and for rain or snow, with a tone or silent.
- **Dictation** (an add-on): hold or tap a shortcut in any app and speak; the words are typed for you. Notchera picks a shortcut no other app has, or press your own. Speech is recognized on this PC by a separate helper, `notchera-voice.exe` (GPL-3.0).
- **iPhone folder**: share one folder with the iPhone's Files app over your private network (SMB 3, encrypted). The iPhone can add files unless you make it read only. It is reachable only through the PC's own Wi-Fi and wired connections.
- **Faster phone transfers:** several files go at once, with speed and time left shown on the phone and the Shelf.
- **Fast mode** for the phone: the PC makes a temporary 5 GHz Wi-Fi network for the phone and turns it off when you are done. A hotspot you already had on is left alone. The phone also gets the PC's internet while it is connected.
- **Transfer results:** after a phone transfer the Shelf shows its size, time, average and best speed, and the PC's Wi-Fi band and link rate where Windows says.
- **Every tab can be hidden** in Settings, add-ons' tabs too; a hidden tab's add-on keeps working.
- **AI usage** also works from the Claude desktop app's sign-in.
- **AI usage shows what you used**, not only what is left: Claude Code and Codex side by side with their limits, today's tokens, sessions, last model and project, and an estimate at API list prices, over a map of your active days. Counted on this PC from the tools' own logs; only the counts are kept.
- **Who is working now** (with AI usage, on Windows): Claude's and Codex's marks on the closed island while they work, with a dot when Claude waits for you and a tick when a turn is done. A click opens the AI tab; a switch in Settings, AI, turns it off.
- **What agents are doing** (with AI usage, on Windows): the AI tab shows each Claude Code and Codex session and each of their subagents while they work: what it reads, edits, runs, searches or calls right now, for how long, and the last things it did. Names only, never the conversation; collected only while the tab is open and kept nowhere. A switch in Settings, AI, turns it off.
- **Code today** (Windows): today's commits, pushes, pulls and changed lines rest on the closed island, and each commit, push and pull gets its own short animation. Projects where Claude Code or Codex worked are found by themselves; add or remove others in Settings, Code today ([details](docs/code-today.md)). It only reads.
- **Control page:** Wi-Fi, Bluetooth, sound, brightness, theme, keep awake and one-tap actions.
- **Terminal page:** PowerShell in the island, with a button for Claude Code.
- **Screen time page:** time per app, today and over seven days. Time kept awake without input is not counted.
- **Arrow keys and touch** to move between pages and open or close the island.
- **New icons and a new logo.**
- **Live light** on the Music page in the album's colours: Glow, Waves or Off.
- **One-time codes** from Gmail on the island.
- **Meeting recorder:** your microphone and the PC's sound in one file, saved on your PC.
- **No account.** The Oyenza account, Pro, the cat and everything that needed Oyenza's server are removed.
- **No update checks** for now.
- **New name:** the app is `notchera.exe` and keeps its data in `%APPDATA%\Notchera`. If Oyenza Studio was used on this PC, its settings, tasks and screen time are copied on first start (the old folder stays) and its Start with Windows entry is moved to Notchera.
