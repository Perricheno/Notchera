# Notes for coding agents

Read this before you change the app. How it is put together: [ARCHITECTURE.md](ARCHITECTURE.md).

Notchera's binary is `notchera.exe`; its crates keep the short names `poni` and `poni-core`, beside `studio-usage` and `studio-diorama`.

## Keep it light

Notchera sits on screen all day, so how little it costs is part of the product: light on CPU, memory and download size, and fast, however many features it gets. Every change follows these:

- **Nothing runs at rest unless the person switched it on or its page is open.** No new thread, timer, poll or network call that keeps going while the island is idle. React to Windows' own notifications where there are some. When something has to repeat, give the interval a reason in a comment and stop it as soon as nothing needs it.
- **Anything that repeats rests when nobody is there:** while the session is locked, the display is off or battery saver is on. The app already knows all three (`App::locked`, `App::display_off`, `st.power.saver`), and ambient animation already pauses for the first two.
- **Motion costs a frame every refresh.** Something that moves by itself on the closed island redraws for as long as it shows. Add one only where people watch it, and let it stop.
- **Load heavy Windows parts when the feature first needs them, not at start.** Performance counters, graphics devices and WinRT classes bring their own libraries.
- **Big data is an add-on, never part of the exe.** Dictionaries, sounds, place lists and models download when first needed, checked against the size and SHA-256 in `poni_core::addons` (`addons/`, `services/addons.rs`). `include_bytes!` is for small things the app can't start without, such as the icon and the font.
- **A new crate needs a reason and its size.** Compare the release exe before and after. Code that runs for moments (a parser, a file format) can be built for size in the workspace `Cargo.toml` (`[profile.release.package.<name>] opt-level = "s"`). Code that runs every frame stays at full speed. After changing dependencies, run `python tools/make_notices.py`.
- **Measure CPU in cycles, not milliseconds.** `TotalProcessorTime`, `GetProcessTimes` and Task Manager count in 15.6 ms clock ticks, so work that takes a fraction of a millisecond shows as zero. Use `QueryProcessCycleTime` or `QueryThreadCycleTime`.
- **Every pull request says what it costs:** download size, memory at rest, and anything new that runs at rest or on every frame. "Nothing new" is a fine answer.

## UI rules

- A page is `height(st)` and `draw(ui, st, area)` (`crates/poni/src/pages/`). All coordinates are DIPs.
- Colours come from `poni_core::geom::palette`, text sizes from `gfx::ts`. Nothing below 11.
- Buttons are `ui.pill` at `PILL_SMALL` or `PILL_REGULAR` height, `PILL_GAP` apart.
- Call `ui.request_anim()` only while something must move every frame. Never animate at rest.
- Pages never call services: they push `Command`s. Services never block the UI thread and never panic; they report through `AppEvent`.
- Everything must work with a mouse and by touch.

## Tests

- Logic belongs in `crates/poni-core` (or `studio-usage`, `studio-diorama`), with tests that run on any system: `cargo test -p poni-core -p studio-usage -p studio-diorama`.
- On Windows: `cargo test --workspace --release`, then `notchera.exe --selftest <dir>`, which draws every state, checks it and writes screenshots and `report.json`. A new visual state gets a scene there.
- Say what you ran and what you did not. A workflow or a feature you could not run is "untested", not "done".

## Files that must not change by accident

Add-on files (`addons/`) are pinned by size and SHA-256 in `poni_core::addons`: a changed byte, a line ending included, is refused by the app. See `.gitattributes`.

## Releases

Tags and releases happen only when the maintainer says so. The version is in the workspace `Cargo.toml` (and `Cargo.lock`), in `crates/poni/res/poni.rc`, and as a heading in `CHANGELOG.md`. Push a tag `vX.Y.Z` that matches it: `.github/workflows/release.yml` builds `notchera.exe` and the installer, writes their SHA-256 sums and creates the GitHub Release.
