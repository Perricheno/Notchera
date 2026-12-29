# Adding a page

A page is one Rust file with two functions. This adds a page called Dice, start to finish.

## 1. The page

Make `crates/poni/src/pages/dice.rs`:

```rust
//! Dice page: one button, one number.

use crate::gfx::{TextStyle, Weight};
use crate::state::AppState;
use crate::ui::{wid, PillStyle, Ui, PILL_REGULAR};
use poni_core::geom::{palette, Rect};
use std::cell::Cell;

thread_local! {
    static ROLLED: Cell<u32> = const { Cell::new(1) };
}

/// Content height in DIPs.
pub fn height(_st: &AppState) -> f32 {
    100.0
}

/// Draw the page and handle its input.
pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let number = TextStyle::new(crate::gfx::ts::DISPLAY).weight(Weight::Semibold).center().color(palette::TEXT);
    ui.c.text(&ROLLED.get().to_string(), Rect::new(area.x, area.y, area.w, 44.0), &number);

    let w = ui.pill_width("Roll", false, false);
    let button = Rect::new(area.x + (area.w - w) / 2.0, area.y + 58.0, w, PILL_REGULAR);
    if ui.pill(wid("dice.roll"), button, "Roll", None, PillStyle::Neutral).clicked {
        ROLLED.set((st.now * 1000.0) as u32 % 6 + 1);
    }
}
```

## 2. Tell the app about it

All of this is in `crates/poni/src/pages/mod.rs`. After the first two lines the compiler names each place still missing.

| Where | Add |
|---|---|
| the modules at the top | `pub mod dice;` |
| `enum PageKind` | `Dice,` |
| `PageKind::ALL` | `PageKind::Dice,` where its tab should stand (before `Addons`), and one more in the array's length |
| `key` | `PageKind::Dice => "dice",` (kept in people's settings: never change it later) |
| `title` | `PageKind::Dice => "Dice",` |
| `icon` | `PageKind::Dice => Icon::Star,` or another from `icons.rs` |
| `content_height` | `PageKind::Dice => dice::height(st),` |
| the `match` that draws the page | `PageKind::Dice => dice::draw(ui, st, area),` |

That is all: the tab, its place in the row, hiding it in Settings, arrow keys and swipes come by themselves.

## 3. When it needs more

- **Something outside the page** (open a file, save, talk to Windows): push a `Command` (`commands.rs`) with `st.cmd(...)` and carry it out in `app.rs`. Pages never call services.
- **Data from outside:** a service in `services/` works on its own thread and answers with an `AppEvent` (`events.rs`), which `app.rs` puts in the state. It never blocks the UI thread, never panics, and rests when its page is closed.
- **A page that changes by itself:** return the next moment from `next_wake`. Call `ui.request_anim()` only while something moves.
- **A switch in Settings:** a field in `poni_core::settings::Settings`, with a default.
- **Windows only:** put `#[cfg(windows)]` on the module and its two arms, and name the page beside `ScreenTime` in `offered` and the `cfg(not(windows))` arms.
- **Off until switched on:** see how `Caffeine` does it (`offered`, `of_addon`, `poni_core::addons`).
- **Logic worth testing** goes in `crates/poni-core`, with its tests.

## 4. Check it

Add `Scene::Page(PageKind::Dice),` to `SCENES` in `selftest.rs` and raise the array's length by one. Then:

```powershell
cargo test --workspace --release
.\target\release\notchera.exe --selftest selftest-out
```

The self-test draws the page, checks it and saves a picture of it in `selftest-out`.

The rules for looks and for staying light are in [AGENTS.md](../AGENTS.md).
