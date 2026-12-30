//! How soon a thread gets a processor. The charts are waited for, and on a Mac
//! full of builds and tests a thread that doesn't say so queues behind them.

use std::cell::Cell;

thread_local! {
    static URGENT: Cell<bool> = const { Cell::new(false) };
}

/// Runs this thread ahead of work nobody is watching. Threads it starts don't
/// follow by themselves: see [`follow`]. Only a Mac has this; where it is
/// refused, the thread runs as it did.
pub fn urgent() {
    URGENT.set(true);
    // SAFETY: changes this thread alone, and 0 is a valid offset.
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

/// What a thread started from this one calls to be as urgent as it is.
pub fn follow() -> impl Fn() + Copy + Send {
    let ahead = URGENT.get();
    move || {
        if ahead {
            urgent();
        }
    }
}
