//! A value that is worked out once in the background while the page shows a skeleton.

use std::sync::mpsc::{channel, Receiver};

pub struct Later<T> {
    rx: Option<Receiver<T>>,
    val: Option<T>,
}

impl<T> Default for Later<T> {
    fn default() -> Self {
        Later { rx: None, val: None }
    }
}

impl<T: Send + 'static> Later<T> {
    /// Starts `f` on the first call; None until it is done.
    pub fn get(&mut self, ctx: &eframe::egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Option<&T> {
        if self.val.is_none() {
            let rx = self.rx.get_or_insert_with(|| {
                let (tx, rx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(f());
                    ctx.request_repaint();
                });
                rx
            });
            self.val = rx.try_recv().ok();
        }
        self.val.as_ref()
    }

    pub fn ready(&self) -> Option<&T> {
        self.val.as_ref()
    }

    /// Work it out again next time.
    pub fn reset(&mut self) {
        *self = Later::default();
    }
}
