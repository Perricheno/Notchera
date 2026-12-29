# Notchera architecture

Notchera is a "living notch" for Windows 10/11: a black island that hangs from the
top centre of the screen, shows live activities (media, timers, pop-ups) while
collapsed, and opens on hover into pages.

The crates keep the short names `poni` and `poni-core`, and the environment variables
the `PONI_` prefix. The binary is `notchera.exe`.

## Crates

| Crate | What |
|---|---|
| `crates/poni-core` | Pure logic and models: geometry and colour, springs, lyrics parsing, Korean and Chinese pronunciation, Pomodoro, tasks, shelf, screen time, settings, the JSON store, the phone drop web server, add-ons with their sizes and SHA-256, the sun and moon, the weather and its provider. No OS calls beyond `std` file and socket I/O, so its tests run on any system. |
| `crates/studio-usage` | The AI usage readers, one per service behind one contract, and the counting of Claude Code's and Codex's logs with the dated API prices. |
| `crates/studio-diorama` | The Diorama theme's pixel-art picture. Pure, no dependencies. |
| `crates/poni` | The app: Win32, Direct2D and WinRT through the `windows` crate. A Mac port lives in `src/mac/`; releases are Windows only. |

## Threads and data flow

```
 services (own threads / COM callbacks)          UI thread (owns everything below)
 ─────────────────────────────────────          ─────────────────────────────────
 media (GSMTC)      ─┐                           App ── AppState (state.rs)
 lyrics (LRCLIB)    ─┤  EventSink.send(AppEvent)  │      ├─ pages/*      draw via Ui, push Commands
 audio (volume)     ─┼──► mpsc + PostMessage ───► │      ├─ activities  collapsed pill content
 bluetooth          ─┤     (WM_APP_EVENT)         │      └─ island       spring-animated outline
 imaging (thumbs)   ─┤                            │
 player, ambient    ─┤  (only while playing)      │
 phone drop (LAN)   ─┘ on demand, while the Shelf's phone panel is open
 frame clock thread ── WM_APP_FRAME (display vblank, only while animating)
```

* **Rendering** (`gfx.rs`): the island window is a fixed-size, per-pixel-alpha layered
  window big enough for the largest island; the island is drawn inside it, so a morph
  never moves or resizes the window.
  * GPU renderer (default): Direct2D on Direct3D 11 (hardware, else WARP) into a
    swap chain shown by DirectComposition. The layered window's own bitmap is then an
    invisible hit mask, so transparent pixels stay click-through.
  * Software renderer (fallback, or `PONI_RENDERER=software`): Direct2D into a DIB
    pushed with `UpdateLayeredWindowIndirect`.
  * All coordinates are DIPs, in window space.
* **Frame clock** (`window.rs`): a thread waits on the display's vblank and posts
  `WM_APP_FRAME`; timestamps are phase-locked to the display (`poni_core::frametime`).
* **Idle = no frames:** frames are produced only while the island animates, a page
  calls `ui.request_anim()`, input arrives, or a live activity is showing. Otherwise
  the clock thread is parked and one-shot timers wake the UI for the next visible change.
* **Window:** `WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`.
  It never takes focus on a click; text fields and the terminal take it while in use.
* **Helper window** (hidden): tray icon, full-screen notifications, power messages.

## Contracts

### Pages (`crates/poni/src/pages/*.rs`)

```rust
pub fn height(st: &AppState) -> f32;                      // content height in DIPs
pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect);  // draw and handle input
```

* Immediate mode: `ui.button(id, rect)` returns hovered, pressed, clicked, rclicked and
  drag. Ids come from `wid("name")` or `wid_n("row", i)` and are unique per frame.
* Drawing goes through `ui.c`, a `Canvas`; text styles through `TextStyle`.
* Side effects are `Command`s. Pages never call services.
* Transient page state lives in `st.ui`.
* Timed changes report their deadline through `pages::next_wake`, so nothing polls.

[docs/ADDING_A_PAGE.md](docs/ADDING_A_PAGE.md) walks through adding one.

### Services (`crates/poni/src/services/*.rs`)

* Failures are logged and the feature is skipped. Never panic, never block the UI thread.
* They talk to the UI only through `sink.send(AppEvent::…)` (`events.rs`).
* COM on worker threads is initialised there; WinRT async `.get()` only on workers.
* A service that only a page needs starts with the page and rests or ends without it
  (`services/quick.rs`, `services/terminal.rs`; `services/agent_live.rs` within the agent watcher).

## Files

| File | What |
|---|---|
| `app.rs`, `app_keys.rs`, `app_touch.rs`, `app_downloads.rs`, `app_player.rs` | message loop, island state machine, input, timers, commands |
| `activities.rs` | collapsed modes, their geometry and drawing |
| `pill/*.rs` | the floating Pill and Diorama themes |
| `gfx.rs`, `icons.rs`, `ui.rs`, `island.rs`, `window.rs` | rendering and UI foundation |
| `state.rs`, `events.rs`, `commands.rs` | shared contracts |
| `pages/*.rs` | the open island's pages |
| `pages/player.rs`, `services/player*.rs`, `services/ambient.rs` | the Music page's own player: radio and songs through `MediaPlayer`, ambient sounds through WASAPI; its decisions are `poni_core::player` |
| `services/*.rs` | everything that talks to Windows, files or the network |
| `settings_window.rs`, `settings_host.rs` | the Advanced settings window |
| `dragdrop.rs`, `shell.rs`, `tray.rs`, `autostart.rs` | OS integration |
| `selftest.rs` | `notchera.exe --selftest <dir>`: every state drawn, checked and saved as screenshots |
| `selftest/film.rs` | the README's films (`PONI_SELFTEST_REEL`), which `tools/media` turns into `docs/media/*.gif` |

## Data

* Settings and data: `%APPDATA%\Notchera\` (`settings.json`, `data.json`, `screentime.json`).
* Cache and log: `%LOCALAPPDATA%\Notchera\` (lyrics, add-on files, `notchera.log`,
  tokens and keys sealed with DPAPI).
* `PONI_HOME` overrides both; the self-test uses it.

## Further reading

[AI usage](docs/ai-usage.md), [Code today](docs/code-today.md), [Mini notices](docs/mini-notices.md), [Downloader](docs/downloader.md) and its
[pins](docs/downloader-pins.md), [Caffeine](docs/caffeine.md).

## Building

```
cargo test -p poni-core -p studio-usage -p studio-diorama   # any system
cargo build --release                                       # Windows (MSVC)
cargo wcheck / cargo wbuild                                 # Windows build from macOS or Linux
```

`tools/make_world_places.py` the city files that name a location (`site/places/`),
`tools/make_notices.py` the third-party notices.
