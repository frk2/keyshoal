//! Copying secrets: the clipboard is cleared 30 seconds after a copy, but
//! only if it still holds what Keyshoal put there. Copying something else in
//! another app, or another copy in Keyshoal, leaves the clipboard alone.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;

pub const CLEAR_AFTER: Duration = Duration::from_secs(30);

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
        let provider = gdk::ContentProvider::for_value(&text.to_value());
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

struct Pending<T> {
    token: T,
    timer: Option<glib::SourceId>,
}

/// One per app.
pub struct SecretClipboard<B: Board> {
    board: B,
    after: Duration,
    pending: RefCell<Option<Pending<B::Token>>>,
}

impl<B: Board + 'static> SecretClipboard<B> {
    pub fn new(board: B, after: Duration) -> Rc<Self> {
        Rc::new(Self {
            board,
            after,
            pending: RefCell::new(None),
        })
    }

    /// Copies `text` and schedules the clear.
    pub fn copy(self: &Rc<Self>, text: &str) {
        let token = self.board.put(text);
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(self.after, move || {
            if let Some(this) = weak.upgrade() {
                if let Some(mut pending) = this.pending.borrow_mut().take() {
                    // This timer is the one firing; don't remove it again.
                    pending.timer = None;
                    if this.board.holds(&pending.token) {
                        this.board.clear();
                    }
                }
            }
        });
        if let Some(old) = self.pending.replace(Some(Pending {
            token,
            timer: Some(timer),
        })) {
            if let Some(timer) = old.timer {
                timer.remove();
            }
        }
    }

    /// Clears now if the clipboard still holds our copy: on lock and on quit.
    pub fn clear_now(&self) {
        if let Some(pending) = self.pending.borrow_mut().take() {
            if let Some(timer) = pending.timer {
                timer.remove();
            }
            if self.board.holds(&pending.token) {
                self.board.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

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
            self.holding.borrow().as_ref().is_some_and(|(s, _)| s == token)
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

    fn run_for(context: &glib::MainContext, duration: Duration) {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn with_context(test: impl FnOnce(&glib::MainContext)) {
        // glib's timeout_add_local uses the global default context, which
        // one thread at a time may own: run these tests one by one.
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        test(&context);
    }

    #[test]
    fn clears_an_unchanged_copy() {
        with_context(|context| {
            let fake = Rc::new(Fake::default());
            let clip = SecretClipboard::new(fake.clone(), Duration::from_millis(60));
            clip.copy("secret");
            run_for(context, Duration::from_millis(20));
            assert_eq!(fake.text().as_deref(), Some("secret"));
            run_for(context, Duration::from_millis(120));
            assert_eq!(fake.text(), None);
        });
    }

    #[test]
    fn leaves_something_copied_elsewhere() {
        with_context(|context| {
            let fake = Rc::new(Fake::default());
            let clip = SecretClipboard::new(fake.clone(), Duration::from_millis(40));
            clip.copy("secret");
            fake.foreign("an address");
            run_for(context, Duration::from_millis(120));
            assert_eq!(fake.text().as_deref(), Some("an address"));
        });
    }

    #[test]
    fn a_new_copy_restarts_the_timer() {
        with_context(|context| {
            let fake = Rc::new(Fake::default());
            let clip = SecretClipboard::new(fake.clone(), Duration::from_millis(100));
            clip.copy("first");
            run_for(context, Duration::from_millis(60));
            clip.copy("second");
            // The first copy's timer would fire here; it was cancelled.
            run_for(context, Duration::from_millis(60));
            assert_eq!(fake.text().as_deref(), Some("second"));
            run_for(context, Duration::from_millis(120));
            assert_eq!(fake.text(), None);
        });
    }

    #[test]
    fn clear_now_only_clears_our_copy() {
        with_context(|_| {
            let fake = Rc::new(Fake::default());
            let clip = SecretClipboard::new(fake.clone(), CLEAR_AFTER);
            clip.copy("secret");
            clip.clear_now();
            assert_eq!(fake.text(), None);
            clip.copy("secret");
            fake.foreign("mine");
            clip.clear_now();
            assert_eq!(fake.text().as_deref(), Some("mine"));
        });
    }
}
