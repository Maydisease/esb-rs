use std::sync::atomic::{AtomicBool, Ordering};

// This flag is set by the CLI to activate the timer. It's put here instead of
// by the timer to discourage code from checking this flag. Only the code that
// creates the root timer should check this flag. Other code should check that
// the timer is not null to detect if the timer is being used or not.
//
// Note: Go uses a mutable package-level `var UseTimer bool`. Rust uses an
// `AtomicBool` so it can be read and set without unsafe code.
pub static USE_TIMER: AtomicBool = AtomicBool::new(false);

pub fn use_timer() -> bool {
    USE_TIMER.load(Ordering::SeqCst)
}

pub fn set_use_timer(value: bool) {
    USE_TIMER.store(value, Ordering::SeqCst);
}
