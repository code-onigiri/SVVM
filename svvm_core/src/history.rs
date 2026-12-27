/// Commands return their inverse. A command may change the active scene.
pub trait EditTarget {
    type Command;
    fn scene(&self) -> usize;
    fn select_scene(&mut self, scene: usize) -> bool;
    fn apply(&mut self, command: Self::Command) -> Result<Self::Command, String>;

    /// Resolve selection-dependent operations once, never when replaying an inverse.
    fn prepare(&self, command: Self::Command) -> Result<Self::Command, String> { Ok(command) }
}

pub struct History<P: EditTarget> {
    undo: Vec<(usize, P::Command)>,
    redo: Vec<(usize, P::Command)>,
}

impl<P: EditTarget> Default for History<P> {
    fn default() -> Self { Self { undo: Vec::new(), redo: Vec::new() } }
}

impl<P: EditTarget> History<P> {
    pub fn pending(&self, redo: bool) -> Option<&(usize, P::Command)> {
        if redo { self.redo.last() } else { self.undo.last() }
    }

    pub fn undo_commands(&self) -> impl Iterator<Item = &P::Command> {
        self.undo.iter().map(|(_, command)| command)
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }

    pub fn record_inverse(&mut self, scene: usize, inverse: P::Command) {
        self.undo.push((scene, inverse));
        self.redo.clear();
    }

    pub fn execute(&mut self, project: &mut P, command: P::Command) -> Result<(), String> {
        let inverse = project.apply(project.prepare(command)?)?;
        self.record_inverse(project.scene(), inverse);
        Ok(())
    }
}

impl<P: EditTarget> History<P> where P::Command: Clone {
    fn replay(&mut self, project: &mut P, redo: bool) -> Result<bool, String> {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some((scene, command)) = from.last() else { return Ok(false) };
        let previous = project.scene();
        if !project.select_scene(*scene) {
            return Err("編集対象のシーンが見つかりません。".into());
        }
        // apply consumes its argument even on failure. Keep the entry until it succeeds.
        let inverse = project.apply(command.clone()).inspect_err(|_| { project.select_scene(previous); })?;
        from.pop();
        to.push((project.scene(), inverse));
        Ok(true)
    }

    pub fn undo(&mut self, project: &mut P) -> Result<bool, String> { self.replay(project, false) }
    pub fn redo(&mut self, project: &mut P) -> Result<bool, String> { self.replay(project, true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scenes { active: usize, values: [i32; 2] }
    impl EditTarget for Scenes {
        type Command = i32;
        fn scene(&self) -> usize { self.active }
        fn select_scene(&mut self, scene: usize) -> bool {
            if scene >= self.values.len() { return false; }
            self.active = scene;
            true
        }
        fn apply(&mut self, value: i32) -> Result<i32, String> {
            if self.values[self.active] < 0 { return Err("locked".into()); }
            Ok(std::mem::replace(&mut self.values[self.active], value))
        }
    }

    #[test]
    fn failed_replay_restores_selection_and_can_be_retried_in_both_directions() {
        let mut scenes = Scenes { active: 1, values: [1, 2] };
        let mut history = History::default();
        history.execute(&mut scenes, 7).unwrap();
        for (redo, current, expected) in [(false, 7, 2), (true, 2, 7)] {
            scenes.active = 0;
            scenes.values[1] = -1;
            assert!(history.replay(&mut scenes, redo).is_err());
            assert_eq!((scenes.active, scenes.values), (0, [1, -1]));
            assert_eq!(history.pending(!redo), None);
            scenes.values[1] = current;
            assert!(history.replay(&mut scenes, redo).unwrap());
            assert_eq!((scenes.active, scenes.values), (1, [1, expected]));
        }
    }

    #[test]
    fn replay_returns_to_the_edited_scene_and_new_edits_discard_redo() {
        let mut scenes = Scenes { active: 1, values: [1, 2] };
        let mut history = History::default();
        history.execute(&mut scenes, 7).unwrap();
        scenes.active = 0;
        assert!(history.undo(&mut scenes).unwrap());
        assert_eq!((scenes.active, scenes.values), (1, [1, 2]));
        assert!(history.redo(&mut scenes).unwrap());
        assert_eq!(scenes.values, [1, 7]);
        history.undo(&mut scenes).unwrap();
        history.execute(&mut scenes, 4).unwrap();
        assert!(!history.redo(&mut scenes).unwrap());
        history.record_inverse(2, 9);
        assert!(history.undo(&mut scenes).is_err());
        assert_eq!(history.pending(false), Some(&(2, 9)));
        assert_eq!(scenes.values, [1, 4]);
    }
}
