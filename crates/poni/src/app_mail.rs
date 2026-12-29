//! One-time codes in the app: the mail watcher's life (it runs only with an
//! account set, codes on, and the PC awake and unlocked), codes found in mail
//! or notifications, their card, and copying.

use super::*;
use crate::commands::MailCmd;
use crate::services::mail::{self, Account, Report, Timing, Watcher};
use poni_core::codes::{find_code, reveals};
use poni_core::mail::{CodeShow, MailStatus, CARD_S};

#[derive(Default)]
pub(super) struct MailApp {
    watcher: Option<Watcher>,
    account: Option<Account>,
    /// Typed just now: saved once the server accepts it.
    unsaved: bool,
    /// The server refused it: not tried again as it is.
    refused: bool,
    /// Which watcher's reports count.
    generation: u32,
    pub(super) asleep: bool,
}

impl App {
    /// At launch: the saved account, if any.
    pub(super) fn mail_start(&mut self) {
        self.mail.account = Account::load(&paths::mail_account_path());
        self.st.codes.account = self.mail.account.as_ref().map(|a| a.address.clone());
        self.st.codes.address = self.st.codes.account.clone().unwrap_or_default();
        self.mail_sync();
    }

    /// Starts or stops the watcher to match how things stand.
    pub(super) fn mail_sync(&mut self) {
        if self.st.settings.codes == CodeShow::Off {
            self.st.codes.codes.clear();
            self.drop_code_card();
        }
        let resting = self.locked || self.mail.asleep || self.st.settings.codes == CodeShow::Off;
        let account = self.mail.account.clone().filter(|_| !self.mail.refused && self.selftest.is_none());
        let Some(account) = account.filter(|_| !resting) else {
            if self.mail.watcher.take().is_some() {
                self.mail.generation += 1;
            }
            if resting && self.mail.account.is_some() && !self.mail.refused {
                self.st.codes.status = MailStatus::Paused;
            }
            return;
        };
        if self.mail.watcher.is_some() {
            return;
        }
        self.mail.generation += 1;
        let generation = self.mail.generation;
        let sink = self.sink.clone();
        let report = move |r| sink.send(AppEvent::Mail(generation, r));
        match mail::watch(account, crate::services::mail_tls::connect, Timing::default(), report) {
            Ok(w) => self.mail.watcher = Some(w),
            Err(e) => {
                pwarn!("mail: cannot start ({e})");
                self.st.codes.status = MailStatus::Offline;
            }
        }
    }

    pub(super) fn mail_command(&mut self, cmd: MailCmd) {
        match cmd {
            MailCmd::Connect => match Account::gmail(&self.st.codes.address, &self.st.codes.password) {
                Ok(account) => {
                    poni_core::mail::wipe(std::mem::take(&mut self.st.codes.password));
                    self.st.codes.account = Some(account.address.clone());
                    self.st.codes.note = None;
                    self.mail.watcher = None;
                    self.mail.account = Some(account);
                    self.mail.unsaved = true;
                    self.mail.refused = false;
                    self.st.codes.status = MailStatus::Connecting;
                    self.mail_sync();
                }
                Err(why) => self.st.codes.note = Some(why),
            },
            MailCmd::Disconnect => {
                self.mail.watcher = None;
                self.mail.generation += 1;
                self.mail.account = None;
                self.mail.unsaved = false;
                self.mail.refused = false;
                self.st.codes.account = None;
                self.st.codes.status = MailStatus::Off;
                self.st.codes.note = None;
                poni_core::mail::wipe(std::mem::take(&mut self.st.codes.password));
                if let Err(e) = crate::services::secret::delete(&paths::mail_account_path()) {
                    pwarn!("mail: cannot erase the saved account ({e})");
                    self.st.codes.note = Some("The saved password could not be erased. Try again.");
                }
            }
            MailCmd::Copy(id) => self.copy_code(id),
        }
        self.request_frame();
    }

    pub(super) fn on_mail(&mut self, generation: u32, report: Report) {
        if generation != self.mail.generation {
            return;
        }
        match report {
            Report::Status(status) => {
                self.st.codes.status = status;
                if status == MailStatus::Refused {
                    self.mail.watcher = None;
                    self.mail.refused = true;
                    // A new one that never worked is forgotten.
                    if std::mem::take(&mut self.mail.unsaved) {
                        self.mail.account = None;
                        self.st.codes.account = None;
                    }
                }
            }
            Report::SignedIn => {
                if let Some(account) = self.mail.account.as_ref().filter(|_| self.mail.unsaved) {
                    match account.save(&paths::mail_account_path()) {
                        Ok(()) => self.mail.unsaved = false,
                        Err(e) => {
                            pwarn!("mail: cannot save the account ({e})");
                            self.st.codes.note = Some("Connected, but the password couldn't be saved on this PC.");
                        }
                    }
                }
            }
            Report::Code { sender, code } => self.found_code(&sender, "", code),
        }
    }

    /// A code in another app's notification shows its card instead of the
    /// message. True when it did.
    pub(super) fn notification_code(&mut self, seen: &poni_core::notifications::Seen) -> bool {
        if self.st.settings.codes == CodeShow::Off {
            return false;
        }
        // A toast's first line is who it's from when more follow.
        let (sender, text) = match seen.lines.split_first() {
            Some((first, rest)) if !rest.is_empty() => (first.clone(), rest.join("\n")),
            _ => (seen.app.clone(), seen.lines.join("\n")),
        };
        let Some(code) = find_code(&sender, &sender, &text) else { return false };
        self.found_code(&sender, &seen.app, code);
        true
    }

    fn found_code(&mut self, sender: &str, app: &str, code: String) {
        if self.st.settings.codes == CodeShow::Off {
            return;
        }
        // The name shows beside the hidden code: one that spells it out is
        // replaced by the app's, or by nothing telling.
        let sender = [sender, app].into_iter().find(|n| !n.is_empty() && !reveals(n, &code)).unwrap_or("New code");
        let now = clock::mono();
        let Some(id) = self.st.codes.codes.add(sender, code, now) else { return };
        // Behind the lock screen, a dark display or a full-screen app it
        // waits on its page: a card held for later could outlive its code.
        if !self.locked && !self.display_off && !self.fullscreen_hidden {
            let notice = Notice {
                icon: Icon::Lock,
                color: self.st.accent,
                title: sender.to_string(),
                title_dim: String::new(),
                subtitle: "One-time code".into(),
                until: now + CARD_S,
                action: Some(NoticeAction::CopyCode(id)),
                inline: None,
                reveal: None,
            };
            self.st.notice = Some(notice);
        }
        self.request_frame();
    }

    /// The code on the clipboard, kept out of its history and cloud sync.
    fn copy_code(&mut self, id: u32) {
        let Some(code) = self.st.codes.codes.get(id).map(|c| c.code()) else { return };
        if !services::clipboard::set_secret_text(self.hwnd, code) {
            return;
        }
        let now = clock::mono();
        self.st.codes.codes.copied(id, now);
        if crate::code_card::on_island(&self.st) == Some(id) {
            if let Some(n) = self.st.notice.as_mut() {
                n.until = now + crate::code_card::COPIED_S;
            }
        }
        self.request_frame();
    }

    /// A click on the closed island while a code's card is up.
    pub(super) fn copy_from_card(&mut self) -> bool {
        let id = crate::code_card::on_island(&self.st).filter(|_| self.mode == Mode::Notice);
        id.inspect(|&id| self.copy_code(id)).is_some()
    }

    fn drop_code_card(&mut self) {
        if crate::code_card::on_island(&self.st).is_some() {
            self.st.notice = None;
        }
    }

    /// Wipes codes past their five minutes (called from `tick`).
    pub(super) fn prune_codes(&mut self, now: f64) {
        if self.st.codes.codes.prune(now) {
            if crate::code_card::on_island(&self.st).is_some_and(|id| self.st.codes.codes.get(id).is_none()) {
                self.st.notice = None;
            }
            self.request_frame();
        }
    }
}
