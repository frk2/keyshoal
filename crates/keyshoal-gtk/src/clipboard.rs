//! Copying secrets: the clipboard is cleared 30 seconds after a copy, but
//! only if it still holds what Keyshoal put there. Copying something else in
//! another app, or another copy in Keyshoal, leaves the clipboard alone.
//!
//! The deadline uses the boot-time clock (see `clock`), and the app checks it
//! every second, so time spent suspended counts.

use std::cell::RefCell;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};

pub const CLEAR_AFTER: Duration = Duration::from_secs(30);
/// The MIME type clipboard managers read to skip secrets in their history.
pub const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";

/// What the clear logic needs from a clipboard. GdkClipboard implements it;
/// the tests use a fake.
pub trait Board {
    type Token;
    /// Puts text on the clipboard and returns a token for that content.
    fn put(&self, text: &str) -> Self::Token;
    /// Whether the clipboard still holds the content behind `token`.
    fn holds(&self, token: &Self::Token) -> bool;
    fn clear(&self);
}

impl Board for gdk::Clipboard {
    type Token = gdk::ContentProvider;

    fn put(&self, text: &str) -> gdk::ContentProvider {
        let provider = secret_provider(text);
        // Setting our own provider cannot fail; GDK only refuses a foreign one.
        let _ = self.set_content(Some(&provider));
        provider
    }

    fn holds(&self, token: &gdk::ContentProvider) -> bool {
        // content() is our provider only while this app still owns the
        // clipboard and nobody replaced it.
        self.is_local() && self.content().as_ref() == Some(token)
    }

    fn clear(&self) {
        let _ = self.set_content(None::<&gdk::ContentProvider>);
    }
}

/// The text, plus a hint that asks clipboard managers (Klipper and others
/// that honour it) not to keep it in their history.
pub fn secret_provider(text: &str) -> gdk::ContentProvider {
    gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_value(&text.to_value()),
        gdk::ContentProvider::for_bytes(PASSWORD_HINT, &glib::Bytes::from_static(b"secret")),
    ])
}

/// One per app.
pub struct SecretClipboard<B: Board> {
    board: B,
    after: Duration,
    clock: Box<dyn Fn() -> Duration>,
    /// The last copy and when to clear it.
    pending: RefCell<Option<(B::Token, Duration)>>,
}

impl<B: Board> SecretClipboard<B> {
    pub fn new(board: B, after: Duration, clock: impl Fn() -> Duration + 'static) -> Self {
        Self {
            board,
            after,
            clock: Box::new(clock),
            pending: RefCell::new(None),
        }
    }

    /// Copies `text`; a later copy replaces this one's deadline.
    pub fn copy(&self, text: &str) {
        let token = self.board.put(text);
        let due = (self.clock)() + self.after;
        self.pending.replace(Some((token, due)));
    }

    /// Clears the copy if its deadline passed. Call it every second.
    pub fn poll(&self) {
        let due = self.pending.borrow().as_ref().map(|(_, due)| *due);
        if due.is_some_and(|due| (self.clock)() >= due) {
            self.clear_now();
        }
    }

    /// Clears now if the clipboard still holds our copy: on lock and on quit.
    pub fn clear_now(&self) {
        if let Some((token, _)) = self.pending.borrow_mut().take()
            && self.board.holds(&token)
        {
            self.board.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// A clipboard where each put gets a new serial, like a new provider.
    #[derive(Default)]
    struct Fake {
        serial: Cell<u32>,
        holding: RefCell<Option<(u32, String)>>,
    }

    impl Board for Rc<Fake> {
        type Token = u32;
        fn put(&self, text: &str) -> u32 {
            let serial = self.serial.get() + 1;
            self.serial.set(serial);
            *self.holding.borrow_mut() = Some((serial, text.to_owned()));
            serial
        }
        fn holds(&self, token: &u32) -> bool {
            self.holding
                .borrow()
                .as_ref()
                .is_some_and(|(s, _)| s == token)
        }
        fn clear(&self) {
            *self.holding.borrow_mut() = None;
        }
    }

    impl Fake {
        /// Another app copies something.
        fn foreign(&self, text: &str) {
            *self.holding.borrow_mut() = Some((0, text.to_owned()));
        }
        fn text(&self) -> Option<String> {
            self.holding.borrow().as_ref().map(|(_, t)| t.clone())
        }
    }

    fn setup() -> (Rc<Fake>, Rc<Cell<u64>>, SecretClipboard<Rc<Fake>>) {
        let fake = Rc::new(Fake::default());
        let now = Rc::new(Cell::new(1000u64));
        let clock = now.clone();
        let clip = SecretClipboard::new(fake.clone(), CLEAR_AFTER, move || {
            Duration::from_secs(clock.get())
        });
        (fake, now, clip)
    }

    #[test]
    fn clears_an_unchanged_copy_after_30_s() {
        let (fake, now, clip) = setup();
        clip.copy("secret");
        now.set(1029);
        clip.poll();
        assert_eq!(fake.text().as_deref(), Some("secret"));
        now.set(1030);
        clip.poll();
        assert_eq!(fake.text(), None);
    }

    #[test]
    fn suspended_time_counts() {
        // The boot-time clock jumps by the suspend; the next poll clears.
        let (fake, now, clip) = setup();
        clip.copy("secret");
        now.set(1000 + 3600);
        clip.poll();
        assert_eq!(fake.text(), None);
    }

    #[test]
    fn leaves_something_copied_elsewhere() {
        let (fake, now, clip) = setup();
        clip.copy("secret");
        fake.foreign("an address");
        now.set(1100);
        clip.poll();
        assert_eq!(fake.text().as_deref(), Some("an address"));
    }

    #[test]
    fn a_new_copy_restarts_the_deadline() {
        let (fake, now, clip) = setup();
        clip.copy("first");
        now.set(1020);
        clip.copy("second");
        now.set(1031);
        clip.poll();
        assert_eq!(fake.text().as_deref(), Some("second"));
        now.set(1050);
        clip.poll();
        assert_eq!(fake.text(), None);
    }

    #[test]
    fn copies_carry_the_clipboard_manager_hint() {
        let provider = secret_provider("secret");
        let formats = provider.formats();
        assert!(formats.contain_mime_type(PASSWORD_HINT));
        assert!(
            formats.contain_mime_type("text/plain;charset=utf-8")
                || formats.contains_type(glib::Type::STRING)
        );
    }

    #[test]
    fn clear_now_only_clears_our_copy() {
        let (fake, _, clip) = setup();
        clip.copy("secret");
        clip.clear_now();
        assert_eq!(fake.text(), None);
        clip.copy("secret");
        fake.foreign("mine");
        clip.clear_now();
        assert_eq!(fake.text().as_deref(), Some("mine"));
    }
}
