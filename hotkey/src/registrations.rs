//! 단축키 등록을 원자적으로 교체한다. 새 조합 등록 실패 시 이전 등록을 보존한다.
use crate::config::Chord;

#[derive(Default)]
pub struct Registrations {
    active: Vec<(i32, Chord)>,
    next_id: i32,
}

impl Registrations {
    pub fn index(&self, id: usize) -> Option<usize> {
        self.active.iter().position(|(current, _)| *current as usize == id)
    }

    pub fn replace(
        &mut self,
        chords: &[Chord],
        mut register: impl FnMut(i32, Chord) -> Result<(), String>,
        mut unregister: impl FnMut(i32),
    ) -> Result<(), String> {
        let mut candidate = Vec::with_capacity(chords.len());
        let mut added = Vec::new();
        for chord in chords {
            if let Some((id, _)) = self.active.iter().find(|(_, old)| old == chord) {
                candidate.push((*id, *chord));
                continue;
            }
            // ID를 재사용하지 않아 재설정 전 큐에 남은 WM_HOTKEY를 무시할 수 있다.
            let id = self.next_id + 1;
            if id > 0xbfff {
                for id in added { unregister(id); }
                return Err("Hotkey ID limit reached; restart Hotkeys.".into());
            }
            self.next_id = id;
            if let Err(error) = register(id, *chord) {
                for id in added { unregister(id); }
                return Err(error);
            }
            added.push(id);
            candidate.push((id, *chord));
        }
        for (id, chord) in &self.active {
            if !chords.contains(chord) { unregister(*id); }
        }
        self.active = candidate;
        Ok(())
    }

    pub fn clear(&mut self, mut unregister: impl FnMut(i32)) {
        for (id, _) in self.active.drain(..) { unregister(id); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CTRL;

    fn chord(key: u16) -> Chord { Chord { modifiers: CTRL, key } }

    #[test]
    fn reload_reuses_existing_chords_and_updates_binding_order() {
        let mut keys = Registrations::default();
        keys.replace(&[chord(65), chord(66)], |_, _| Ok(()), |_| {}).unwrap();
        let old = keys.active.clone();
        keys.replace(&[chord(66), chord(65)], |_, _| panic!("already registered"), |_| panic!("still used")).unwrap();
        assert_eq!(keys.index(old[1].0 as usize), Some(0));
        assert_eq!(keys.index(old[0].0 as usize), Some(1));
    }

    #[test]
    fn conflict_rolls_back_only_new_keys_and_preserves_old_bindings() {
        let mut keys = Registrations::default();
        keys.replace(&[chord(65)], |_, _| Ok(()), |_| {}).unwrap();
        let old = keys.active.clone();
        let mut released = Vec::new();
        assert!(keys.replace(
            &[chord(66), chord(67)],
            |_, key| if key.key == 67 { Err("conflict".into()) } else { Ok(()) },
            |id| released.push(id),
        ).is_err());
        assert_eq!(keys.active, old);
        assert_eq!(released, vec![2]);
    }

    #[test]
    fn pause_releases_keys_and_resume_does_not_reuse_queued_ids() {
        let mut keys = Registrations::default();
        keys.replace(&[chord(65)], |_, _| Ok(()), |_| {}).unwrap();
        let stale = keys.active[0].0;
        let mut released = Vec::new();
        keys.clear(|id| released.push(id));
        assert_eq!(released, vec![stale]);
        assert!(keys.index(stale as usize).is_none());
        keys.replace(&[chord(65)], |_, _| Ok(()), |_| {}).unwrap();
        assert!(keys.index(stale as usize).is_none());
        assert_eq!(keys.index(keys.active[0].0 as usize), Some(0));
    }

    #[test]
    fn failed_resume_leaves_all_keys_released() {
        let mut keys = Registrations::default();
        let mut released = Vec::new();
        assert!(keys.replace(
            &[chord(65), chord(66)],
            |_, key| if key.key == 66 { Err("busy".into()) } else { Ok(()) },
            |id| released.push(id),
        ).is_err());
        assert!(keys.active.is_empty());
        assert_eq!(released, vec![1]);
    }
}
