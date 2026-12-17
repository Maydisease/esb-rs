use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Condvar, Mutex};

/// Go's "sync.WaitGroup" is not thread-safe. Specifically it's not safe to call
/// "Add" concurrently with "Wait", which is problematic because we have a case
/// where we would like to do that.
///
/// This is a simple alternative implementation of "sync.WaitGroup" that is
/// thread-safe and that works for our purposes. We don't need to worry about
/// multiple waiters so the implementation can be very simple.
pub struct ThreadSafeWaitGroup {
    counter: AtomicI32,

    // This plays the role of the Go version's channel with a capacity of one
    channel: Mutex<bool>,
    condvar: Condvar,
}

pub fn make_thread_safe_wait_group() -> ThreadSafeWaitGroup {
    ThreadSafeWaitGroup { counter: AtomicI32::new(0), channel: Mutex::new(false), condvar: Condvar::new() }
}

impl ThreadSafeWaitGroup {
    pub fn add(&self, delta: i32) {
        let counter = self.counter.fetch_add(delta, Ordering::SeqCst) + delta;
        if counter == 0 {
            // Send on the channel, blocking while it's full
            let mut full = self.channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while *full {
                full = self.condvar.wait(full).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            *full = true;
            self.condvar.notify_all();
        } else if counter < 0 {
            panic!("sync: negative WaitGroup counter");
        }
    }

    pub fn done(&self) {
        self.add(-1);
    }

    pub fn wait(&self) {
        // Receive from the channel, blocking while it's empty
        let mut full = self.channel.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while !*full {
            full = self.condvar.wait(full).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *full = false;
        self.condvar.notify_all();
    }
}
