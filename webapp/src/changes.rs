//! What tells the pages that items changed since they were read.

use leptos::prelude::*;

#[derive(Clone, Copy)]
pub struct Changes {
    /// A player that was left has saved its position. That's after the next page asked for its
    /// data, so pages showing progress ask again.
    pub progress: Trigger,
    /// An item was marked as watched or put on a list, here. Its card shows it by itself; pages
    /// where other things follow from it ask again.
    pub edits: Trigger,
    /// A library was added, renamed or deleted.
    pub libraries: Trigger,
}

impl Changes {
    pub fn track(self) {
        self.progress.track();
        self.edits.track();
    }
}

pub fn provide() {
    provide_context(Changes {
        progress: Trigger::new(),
        edits: Trigger::new(),
        libraries: Trigger::new(),
    });
}

pub fn use_changes() -> Changes {
    expect_context()
}
