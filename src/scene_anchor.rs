use std::{cell::Cell, rc::{Rc, Weak}};

#[derive(Default)]
pub(super) struct Anchors {
    tabs: Vec<Weak<Cell<Option<usize>>>>,
}

impl Anchors {
    pub(super) fn attach(&mut self, index: usize) -> Rc<Cell<Option<usize>>> {
        self.tabs.retain(|tab| tab.strong_count() > 0);
        let tab = Rc::new(Cell::new(Some(index)));
        self.tabs.push(Rc::downgrade(&tab));
        tab
    }

    pub(super) fn swap(&mut self, left: usize) {
        self.update(|index| Some(if index == left { left + 1 } else if index == left + 1 { left } else { index }));
    }

    pub(super) fn insert(&mut self, index: usize, count: usize) {
        self.update(|tab| Some(if tab >= index { tab + count } else { tab }));
    }

    pub(super) fn remove(&mut self, index: usize, count: usize) {
        self.update(|tab| {
            if tab < index { Some(tab) } else if tab < index + count { None } else { Some(tab - count) }
        });
    }

    pub(super) fn clear(&mut self) {
        self.update(|_| None);
    }

    fn update(&mut self, update: impl Fn(usize) -> Option<usize>) {
        self.tabs.retain(|tab| {
            let Some(tab) = tab.upgrade() else { return false };
            tab.set(tab.get().and_then(&update));
            tab.get().is_some()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::Anchors;

    #[test]
    fn tracks_tabs_across_scene_changes() {
        let mut anchors = Anchors::default();
        let tabs: Vec<_> = (0..5).map(|index| anchors.attach(index)).collect();

        anchors.swap(1);
        assert_eq!(tabs.iter().map(|tab| tab.get()).collect::<Vec<_>>(), [Some(0), Some(2), Some(1), Some(3), Some(4)]);

        anchors.insert(1, 2);
        assert_eq!(tabs.iter().map(|tab| tab.get()).collect::<Vec<_>>(), [Some(0), Some(4), Some(3), Some(5), Some(6)]);

        anchors.remove(1, 3);
        assert_eq!(tabs.iter().map(|tab| tab.get()).collect::<Vec<_>>(), [Some(0), Some(1), None, Some(2), Some(3)]);

        anchors.clear();
        assert_eq!(tabs.iter().map(|tab| tab.get()).collect::<Vec<_>>(), [None; 5]);
    }
}
