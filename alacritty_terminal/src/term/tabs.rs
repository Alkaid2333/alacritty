use std::ops::{Index, IndexMut};

use crate::index::Column;

/// Default tab interval, corresponding to terminfo `it` value.
const INITIAL_TABSTOPS: usize = 8;

pub(super) struct TabStops {
    tabs: Vec<bool>,
}

impl TabStops {
    #[inline]
    pub(super) fn new(columns: usize) -> TabStops {
        TabStops { tabs: (0..columns).map(|i| i % INITIAL_TABSTOPS == 0).collect() }
    }

    /// Remove all tabstops.
    #[inline]
    pub(super) fn clear_all(&mut self) {
        self.tabs.fill(false);
    }

    /// Increase tabstop capacity.
    #[inline]
    pub(super) fn resize(&mut self, columns: usize) {
        let previous = self.tabs.len();
        self.tabs.truncate(columns);
        self.tabs.extend((previous..columns).map(|i| i % INITIAL_TABSTOPS == 0));
    }
}

impl Index<Column> for TabStops {
    type Output = bool;

    fn index(&self, index: Column) -> &bool {
        &self.tabs[index.0]
    }
}

impl IndexMut<Column> for TabStops {
    fn index_mut(&mut self, index: Column) -> &mut bool {
        self.tabs.index_mut(index.0)
    }
}
