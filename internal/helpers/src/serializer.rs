use std::sync::{Condvar, Mutex};

/// Each call to "enter(i)" doesn't start until "leave(i-1)" is called
pub struct Serializer {
    // Each of these plays the role of a Go "sync.WaitGroup" with a count of one
    flags: Vec<(Mutex<bool>, Condvar)>,
}

pub fn make_serializer(count: usize) -> Serializer {
    Serializer { flags: (0..count).map(|_| (Mutex::new(false), Condvar::new())).collect() }
}

impl Serializer {
    pub fn enter(&self, i: usize) {
        if i > 0 {
            let (done, condvar) = &self.flags[i - 1];
            let mut done = done.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while !*done {
                done = condvar.wait(done).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        }
    }

    pub fn leave(&self, i: usize) {
        let (done, condvar) = &self.flags[i];
        *done.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }
}
