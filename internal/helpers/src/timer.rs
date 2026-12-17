use std::sync::Mutex;
use std::time::Instant;

use logger::{Log, MsgData, MsgKind, Range, MSG_ID_NONE};

/// In Go this is used through a "*Timer" that is nil when timing is off, and
/// every method does nothing for a nil timer. Here the timer itself is either
/// enabled or disabled: "Timer::default()" is the nil timer and
/// "Timer::new()" is "&Timer{}".
#[derive(Default)]
pub struct Timer {
    data: Option<Mutex<Vec<TimerData>>>,
}

#[derive(Clone)]
struct TimerData {
    time: Instant,
    name: String,
    is_end: bool,
}

impl Timer {
    pub fn new() -> Timer {
        Timer { data: Some(Mutex::new(Vec::new())) }
    }

    pub fn is_enabled(&self) -> bool {
        self.data.is_some()
    }

    fn push(&self, name: &str, is_end: bool) {
        if let Some(data) = &self.data {
            let item = TimerData { name: name.to_string(), time: Instant::now(), is_end };
            data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(item);
        }
    }

    pub fn begin(&self, name: &str) {
        self.push(name, false);
    }

    pub fn end(&self, name: &str) {
        self.push(name, true);
    }

    pub fn fork(&self) -> Timer {
        if self.data.is_some() {
            return Timer::new();
        }
        Timer::default()
    }

    pub fn join(&self, other: &Timer) {
        if let (Some(data), Some(other)) = (&self.data, &other.data) {
            let other = other.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            data.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).extend(other);
        }
    }

    pub fn log(&self, log: &Log) {
        let Some(data) = &self.data else {
            return;
        };
        let data = data.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        struct Pair<'a> {
            timer_data: &'a TimerData,
            index: usize,
        }

        let mut notes: Vec<MsgData> = Vec::new();
        let mut stack: Vec<Pair> = Vec::new();
        let mut indent: usize = 0;

        for item in data.iter() {
            if !item.is_end {
                let top = Pair { timer_data: item, index: notes.len() };
                notes.push(MsgData { disable_maximum_width: true, ..Default::default() });
                stack.push(top);
                indent += 1;
            } else {
                indent -= 1;
                let top = stack.pop().expect("Internal error");
                if item.name != top.timer_data.name {
                    panic!("Internal error");
                }
                notes[top.index].text = format!(
                    "{}{}: {}ms",
                    "  ".repeat(indent),
                    top.timer_data.name,
                    item.time.duration_since(top.timer_data.time).as_millis()
                );
            }
        }

        log.add_id_with_notes(
            MSG_ID_NONE,
            MsgKind::Info,
            None,
            Range::default(),
            "Timing information (times may not nest hierarchically due to parallelism)",
            notes,
        );
    }
}
