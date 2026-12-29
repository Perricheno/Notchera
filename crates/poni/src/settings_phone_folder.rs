//! Settings for a Windows share. Editing is only possible while it is off.
use super::*;
use crate::services::phone_folder::Action;
use poni_core::phone_folder::PRIVATE;

pub(super) const HEIGHT: f32 = 466.0;

fn button(ui: &mut Ui, view: Rect, row: Rect, label: &str, id: &str, icon: Icon) -> bool {
    let w = ui.pill_width(label, true, true);
    let r = Rect::new(row.right() - w, row.center().y - PILL_SMALL / 2., w, PILL_SMALL);
    if !visible(r, view).is_some_and(|v| v.h >= r.h - 0.5) {
        return false;
    }
    ui.pill(wid(id), r, label, Some(icon), PillStyle::Utility).clicked
}
fn line(ui: &mut Ui, r: Rect, label: &str, value: &str, space: f32) {
    ui.c.text(label, Rect::new(r.x, r.y, 108., r.h), &TextStyle::body());
    ui.c.text(
        value,
        Rect::new(r.x + 108., r.y, r.w - 108. - space, r.h),
        &if label == "Password" {
            TextStyle::footnote().mono()
        } else {
            TextStyle::body()
        }
        .color(palette::TEXT_DIM),
    );
}

pub(super) fn draw(ui: &mut Ui, st: &mut AppState, r: Rect, view: Rect, sf: &Surfaces) {
    let accent = st.accent;
    let m = &mut st.phone_folder;
    let mut action = None;
    if !m.visible {
        m.visible = true;
        action = Some(Action::Refresh);
    }
    let configured = m.configured();
    let online = m.online();
    let editable = !configured && !m.busy;
    let rows = |i: usize| Rect::new(r.x + ROW_PAD, r.y + 60. + 42. * i as f32, r.w - 2. * ROW_PAD, 42.);
    let title = Rect::new(r.x + ROW_PAD, r.y + 2., r.w - 2. * ROW_PAD, 56.);
    fill_group(ui, Rect::new(r.x, r.y, r.w, 186.), sf.group);
    let status = if m.busy {
        "Working…"
    } else if !m.message.is_empty() {
        m.message
    } else if m.address.is_empty() && configured {
        "Private networks only. Turn off to remove the share and account."
    } else if m.address.is_empty() {
        PRIVATE
    } else if configured {
        "On · Private network only. Turn off to change access."
    } else {
        "Off · Windows will ask for administrator approval."
    };
    let text = if m.recovery { "Cleanup required" } else { "Share with Files" };
    ui.c.text(
        text,
        Rect::new(title.x, title.y + 6., title.w, 21.),
        &TextStyle::body().weight(Weight::Semibold),
    );
    ui.c.text(
        status,
        Rect::new(title.x, title.y + 27., title.w - if m.recovery { 110. } else { 52. }, 20.),
        &TextStyle::footnote().color(palette::TEXT_DIM),
    );
    if m.recovery {
        if button(ui, view, title, "Clean up", "phone_folder.cleanup", Icon::Reset) && !m.busy {
            action = Some(Action::Remove)
        }
    } else {
        let sw = Rect::new(title.right() - SWITCH_W, title.center().y - SWITCH_H / 2., SWITCH_W, SWITCH_H);
        draw_switch_at(ui.c, sw, if configured { 1. } else { 0. }, accent);
        if !m.busy && visible(title, view).is_some_and(|hit| ui.button(wid("phone_folder.toggle"), hit).clicked) {
            action = Some(if configured { Action::Remove } else { Action::Enable });
        }
    }
    for i in 0..3 {
        let row = rows(i);
        ui.c.fill_rect(Rect::new(row.x, row.y, row.w, 1. / ui.c.scale().max(1.)), RULE);
    }
    let folder = rows(0);
    let path = if m.folder.path.is_empty() {
        r"%USERPROFILE%\Notchera"
    } else {
        &m.folder.path
    };
    let reset = editable && !path.ends_with(r"\Notchera");
    line(ui, folder, "Folder", path, if reset { 200. } else { 108. });
    if !m.busy
        && !m.recovery
        && button(
            ui,
            view,
            folder,
            if editable { "Choose" } else { "Open" },
            "phone_folder.pick",
            Icon::Folder,
        )
    {
        if editable {
            action = Some(Action::Pick)
        } else {
            st.cmds.push(Command::OpenPath(m.folder.path.clone()))
        }
    }
    if reset {
        let mut left = folder;
        left.w -= ui.pill_width("Choose", true, true) + PILL_GAP;
        if button(ui, view, left, "Default", "phone_folder.default", Icon::Reset) {
            action = Some(Action::Default)
        }
    }
    let access = rows(1);
    line(ui, access, "Access", if m.folder.write { "Read and write" } else { "Read only" }, 130.);
    if editable
        && button(
            ui,
            view,
            access,
            if m.folder.write { "Read only" } else { "Allow writes" },
            "phone_folder.access",
            Icon::Folder,
        )
    {
        m.folder.write = !m.folder.write;
        ui.request_repaint();
    }
    let encryption = rows(2);
    line(
        ui,
        encryption,
        "Encryption",
        if m.folder.unencrypted { "Optional" } else { "Required (SMB 3)" },
        128.,
    );
    if editable
        && button(
            ui,
            view,
            encryption,
            if m.folder.unencrypted { "Require" } else { "Make optional" },
            "phone_folder.encrypt",
            Icon::Reset,
        )
    {
        m.folder.unencrypted = !m.folder.unencrypted;
        ui.request_repaint();
    }
    let card = Rect::new(r.x, r.y + 202., r.w, 126.);
    fill_group(ui, card, sf.group);
    let account = |i: usize| Rect::new(card.x + ROW_PAD, card.y + i as f32 * 42., card.w - 2. * ROW_PAD, 42.);
    line(
        ui,
        account(0),
        "Server",
        if online { &m.address } else { "Available when sharing is on" },
        100.,
    );
    if !m.busy && button(ui, view, account(0), "Refresh", "phone_folder.refresh", Icon::Reset) {
        action = Some(Action::Refresh)
    }
    line(ui, account(1), "User name", if online { &m.user } else { "—" }, 0.);
    let pass = account(2);
    let reveal = m.revealed.as_ref();
    line(
        ui,
        pass,
        "Password",
        if online {
            reveal.map_or("••••••••••••", |p| p.0.as_str())
        } else {
            "—"
        },
        174.,
    );
    if online {
        if button(ui, view, pass, "Copy", "phone_folder.copy", Icon::Copy) {
            action = Some(Action::Copy)
        }
        let mut left = pass;
        left.w -= ui.pill_width("Copy", true, true) + PILL_GAP;
        if button(
            ui,
            view,
            left,
            if reveal.is_some() { "Hide" } else { "Show" },
            "phone_folder.show",
            Icon::Eye,
        ) {
            action = Some(Action::Show)
        }
    }
    let lines = [
        "On your iPhone",
        "1. Join the same Wi-Fi. Open Files → Browse → … → Connect to Server.",
        "2. Enter the server address and tap Connect.",
        "3. Choose Registered User and enter the name and password above.",
        if configured {
            "Sharing stays on when Notchera closes. Turn it off before uninstalling."
        } else {
            "Choose a subfolder of Documents, Downloads, Desktop, Pictures, Music or Videos."
        },
        if !m.busy && (m.address.is_empty() || m.message == PRIVATE) {
            "For home Wi-Fi, go to Settings → Network & internet → Wi-Fi → your network → Private."
        } else if m.folder.unencrypted {
            "Optional encryption allows unencrypted transfers. Use only on trusted networks."
        } else {
            "Encryption requires SMB 3 support on your iPhone."
        },
    ];
    for (i, text) in lines.iter().enumerate() {
        let style = if i == 0 {
            TextStyle::body().weight(Weight::Semibold)
        } else {
            TextStyle::footnote().color(palette::TEXT_DIM)
        };
        ui.c.text(text, Rect::new(r.x + 2., r.y + 340. + i as f32 * 20., r.w - 4., 20.), &style);
    }
    if let Some(a) = action {
        st.cmd(Command::PhoneFolder(a))
    }
}

/// Exercise the real Settings view without a window, network or service.
#[test]
fn phone_folder_scenes() {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut gfx = crate::gfx::Gfx::new(96., HWND::default()).unwrap().software_only();
    let mut st = AppState::new(Default::default(), Default::default());
    let card = Rect::new(20., 20., CARD_W, CARD_H);
    let frame = Frame {
        card,
        own_chrome: true,
        top: 0.,
        still: true,
    };
    let full = RECT {
        left: 0,
        top: 0,
        right: 880,
        bottom: 620,
    };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/phone_folder-settings");
    std::fs::create_dir_all(&dir).unwrap();
    gfx.set_surface(full.right, full.bottom).unwrap();
    for (light, name) in [(false, "on"), (true, "public")] {
        let mut view = View::new(Section::PhoneFolder);
        st.phone_folder = crate::services::phone_folder::Model::scene(light);
        gfx.set_look(poni_core::look::glass(light));
        gfx.request_capture(full);
        view.draw(&mut gfx.begin(full).unwrap(), &mut st, 1., frame, light);
        gfx.end().unwrap();
        let px = gfx.take_capture();
        assert_eq!(px.len(), 880 * 620 * 4);
        assert_eq!(view.hit_rect(wid("phone_folder.copy")).is_some(), !light);
        assert!(view.hit_rect(wid("phone_folder.toggle")).is_some());
        assert!(st.cmds.is_empty());
        crate::png::save_pbgra(dir.join(format!("{name}.png")), 880, 620, &px).unwrap();
    }
    drop(gfx);
    if init.is_ok() {
        unsafe { CoUninitialize() }
    }
}
