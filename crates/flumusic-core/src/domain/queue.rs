use super::error::PlaybackError;
use super::types::{RepeatMode, Track};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioQueue {
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub repeat_mode: RepeatMode,
    pub shuffle_enabled: bool,
    pub shuffle_order: Vec<usize>,
}

impl Default for AudioQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioQueue {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            current_index: None,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        }
    }

    pub fn from_tracks(items: Vec<Track>) -> Self {
        let current_index = if items.is_empty() { None } else { Some(0) };
        Self {
            items,
            current_index,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.items.get(idx))
    }

    pub fn push(&mut self, track: Track) {
        let new_idx = self.items.len();
        self.items.push(track);
        if self.current_index.is_none() {
            self.current_index = Some(0);
        }
        if self.shuffle_enabled {
            self.shuffle_order.push(new_idx);
        }
    }

    pub fn insert_next(&mut self, track: Track) {
        if self.items.is_empty() {
            self.items.push(track);
            self.current_index = Some(0);
            if self.shuffle_enabled {
                self.shuffle_order.push(0);
            }
            return;
        }

        let insert_at = match self.current_index {
            Some(cur) => cur.saturating_add(1).min(self.items.len()),
            None => self.items.len(),
        };

        self.items.insert(insert_at, track);

        if self.shuffle_enabled {
            for idx in &mut self.shuffle_order {
                if *idx >= insert_at {
                    *idx = idx.saturating_add(1);
                }
            }
            let insert_shuffle_pos = self
                .current_index
                .and_then(|cur| self.shuffle_order.iter().position(|&idx| idx == cur))
                .map(|pos| pos.saturating_add(1));

            match insert_shuffle_pos {
                Some(pos) if pos <= self.shuffle_order.len() => {
                    self.shuffle_order.insert(pos, insert_at);
                }
                _ => {
                    self.shuffle_order.push(insert_at);
                }
            }
        }
    }

    pub fn remove(&mut self, index: usize) -> Result<Track, PlaybackError> {
        let queue_len = self.items.len();
        if index >= queue_len {
            return Err(PlaybackError::InvalidQueueIndex {
                requested: index,
                queue_len,
                recoverable: true,
            });
        }

        let removed = self.items.remove(index);

        self.current_index = match self.current_index {
            None => None,
            Some(_) if self.items.is_empty() => None,
            Some(cur) if cur == index => Some(cur.min(self.items.len().saturating_sub(1))),
            Some(cur) if cur > index => Some(cur.saturating_sub(1)),
            Some(cur) => Some(cur),
        };

        if self.shuffle_enabled {
            self.shuffle_order.retain(|&idx| idx != index);
            for idx in &mut self.shuffle_order {
                if *idx > index {
                    *idx = idx.saturating_sub(1);
                }
            }
        }

        Ok(removed)
    }

    pub fn reorder(&mut self, from: usize, to: usize) -> Result<(), PlaybackError> {
        let queue_len = self.items.len();
        if from >= queue_len {
            return Err(PlaybackError::InvalidQueueIndex {
                requested: from,
                queue_len,
                recoverable: true,
            });
        }
        if to >= queue_len {
            return Err(PlaybackError::InvalidQueueIndex {
                requested: to,
                queue_len,
                recoverable: true,
            });
        }
        if from == to {
            return Ok(());
        }

        let item = self.items.remove(from);
        self.items.insert(to, item);

        self.current_index = self.current_index.map(|cur| remap_index(cur, from, to));

        if self.shuffle_enabled {
            for idx in &mut self.shuffle_order {
                *idx = remap_index(*idx, from, to);
            }
        }

        Ok(())
    }

    pub fn select(&mut self, index: usize) -> Result<&Track, PlaybackError> {
        let queue_len = self.items.len();
        let track = self
            .items
            .get(index)
            .ok_or(PlaybackError::InvalidQueueIndex {
                requested: index,
                queue_len,
                recoverable: true,
            })?;
        self.current_index = Some(index);
        Ok(track)
    }

    pub fn set_repeat_mode(&mut self, mode: RepeatMode) {
        self.repeat_mode = mode;
    }

    pub fn set_shuffle(&mut self, enabled: bool, seed: u64) {
        self.shuffle_enabled = enabled;
        if !enabled {
            self.shuffle_order.clear();
            return;
        }

        let len = self.items.len();
        self.shuffle_order = (0..len).collect();
        if len <= 1 {
            return;
        }

        let mut prng_state = seed;
        for i in (1..len).rev() {
            let bound = (i as u64).saturating_add(1);
            let j = (splitmix64(&mut prng_state) % bound) as usize;
            self.shuffle_order.swap(i, j);
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<&Track> {
        let next_idx = self.next_index()?;
        self.current_index = Some(next_idx);
        self.items.get(next_idx)
    }

    pub fn previous(&mut self) -> Option<&Track> {
        let prev_idx = self.previous_index()?;
        self.current_index = Some(prev_idx);
        self.items.get(prev_idx)
    }

    pub fn peek_next(&self) -> Option<&Track> {
        self.next_index().and_then(|idx| self.items.get(idx))
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current_index = None;
        self.shuffle_order.clear();
    }

    pub fn validate_invariants(&self) -> Result<(), PlaybackError> {
        if self.items.is_empty() {
            if self.current_index.is_some() {
                return Err(PlaybackError::InternalInvariantViolation {
                    detail: "empty queue cannot have current_index".to_string(),
                    recoverable: false,
                });
            }
            if !self.shuffle_order.is_empty() {
                return Err(PlaybackError::InternalInvariantViolation {
                    detail: "empty queue cannot have shuffle_order".to_string(),
                    recoverable: false,
                });
            }
        }

        if let Some(index) = self.current_index {
            if index >= self.items.len() {
                return Err(PlaybackError::InternalInvariantViolation {
                    detail: format!(
                        "current_index {index} out of bounds for queue length {}",
                        self.items.len()
                    ),
                    recoverable: false,
                });
            }
        }

        if self.shuffle_enabled {
            if self.shuffle_order.len() != self.items.len() {
                return Err(PlaybackError::InternalInvariantViolation {
                    detail: format!(
                        "shuffle_order length {} does not match queue length {}",
                        self.shuffle_order.len(),
                        self.items.len()
                    ),
                    recoverable: false,
                });
            }

            let mut seen = vec![false; self.items.len()];
            for &idx in &self.shuffle_order {
                let slot =
                    seen.get_mut(idx)
                        .ok_or_else(|| PlaybackError::InternalInvariantViolation {
                            detail: format!(
                            "shuffle_order contains out-of-bounds index {idx} for queue length {}",
                            self.items.len()
                        ),
                            recoverable: false,
                        })?;
                if *slot {
                    return Err(PlaybackError::InternalInvariantViolation {
                        detail: format!("shuffle_order contains duplicate index {idx}"),
                        recoverable: false,
                    });
                }
                *slot = true;
            }
        }

        Ok(())
    }

    fn next_index(&self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }

        match self.repeat_mode {
            RepeatMode::One => self.current_index.filter(|&idx| idx < self.items.len()),
            RepeatMode::Off | RepeatMode::All => {
                if self.shuffle_enabled {
                    match self.current_index {
                        None => self.shuffle_order.first().copied(),
                        Some(cur) => {
                            let pos = self.shuffle_order.iter().position(|&idx| idx == cur)?;
                            let next_pos = pos.saturating_add(1);
                            if next_pos < self.shuffle_order.len() {
                                self.shuffle_order.get(next_pos).copied()
                            } else if self.repeat_mode == RepeatMode::All {
                                self.shuffle_order.first().copied()
                            } else {
                                None
                            }
                        }
                    }
                } else {
                    match self.current_index {
                        None => Some(0),
                        Some(cur) => {
                            let next_pos = cur.saturating_add(1);
                            if next_pos < self.items.len() {
                                Some(next_pos)
                            } else if self.repeat_mode == RepeatMode::All {
                                Some(0)
                            } else {
                                None
                            }
                        }
                    }
                }
            }
        }
    }

    fn previous_index(&self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }

        match self.repeat_mode {
            RepeatMode::One => self.current_index.filter(|&idx| idx < self.items.len()),
            RepeatMode::Off | RepeatMode::All => {
                if self.shuffle_enabled {
                    match self.current_index {
                        None => self.shuffle_order.last().copied(),
                        Some(cur) => {
                            let pos = self.shuffle_order.iter().position(|&idx| idx == cur)?;
                            if pos > 0 {
                                self.shuffle_order.get(pos.saturating_sub(1)).copied()
                            } else if self.repeat_mode == RepeatMode::All {
                                self.shuffle_order.last().copied()
                            } else {
                                None
                            }
                        }
                    }
                } else {
                    match self.current_index {
                        None => self.items.len().checked_sub(1),
                        Some(cur) => {
                            if cur > 0 {
                                Some(cur.saturating_sub(1))
                            } else if self.repeat_mode == RepeatMode::All {
                                self.items.len().checked_sub(1)
                            } else {
                                None
                            }
                        }
                    }
                }
            }
        }
    }
}

fn remap_index(idx: usize, from: usize, to: usize) -> usize {
    if idx == from {
        to
    } else if from < to && idx > from && idx <= to {
        idx.saturating_sub(1)
    } else if from > to && idx >= to && idx < from {
        idx.saturating_add(1)
    } else {
        idx
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::{ProviderId, TrackId};

    fn make_track(id: &str) -> Track {
        Track {
            id: TrackId {
                provider: ProviderId::YouTube,
                external_id: id.to_string(),
            },
            title: format!("Track {id}"),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: 120_000,
            artwork_url: None,
            explicit: false,
        }
    }

    fn track_id(track: Option<&Track>) -> Option<&str> {
        track.map(|t| t.id.external_id.as_str())
    }

    #[test]
    fn new_and_default_are_empty_and_valid() {
        let q = AudioQueue::default();
        assert!(q.is_empty());
        assert_eq!(q.len(), 0);
        assert!(q.current_track().is_none());
        assert_eq!(q.repeat_mode, RepeatMode::Off);
        assert!(!q.shuffle_enabled);
        assert!(q.shuffle_order.is_empty());
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn from_tracks_handles_empty_and_non_empty() {
        let empty = AudioQueue::from_tracks(Vec::new());
        assert!(empty.is_empty());
        assert!(empty.current_index.is_none());
        assert!(empty.validate_invariants().is_ok());

        let q = AudioQueue::from_tracks(vec![make_track("1"), make_track("2")]);
        assert_eq!(q.len(), 2);
        assert_eq!(q.current_index, Some(0));
        assert_eq!(track_id(q.current_track()), Some("1"));
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn push_and_insert_next_without_shuffle() {
        let mut q = AudioQueue::new();
        q.insert_next(make_track("1"));
        assert_eq!(q.current_index, Some(0));
        assert_eq!(track_id(q.current_track()), Some("1"));

        q.push(make_track("3"));
        q.insert_next(make_track("2"));
        let ids: Vec<&str> = q.items.iter().map(|t| t.id.external_id.as_str()).collect();
        assert_eq!(ids, vec!["1", "2", "3"]);
        assert_eq!(q.current_index, Some(0));
        assert!(q.validate_invariants().is_ok());

        q.current_index = None;
        q.insert_next(make_track("4"));
        assert_eq!(q.len(), 4);
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn push_and_insert_next_with_shuffle() {
        let mut q = AudioQueue::from_tracks(vec![make_track("1"), make_track("2")]);
        q.set_shuffle(true, 42);
        assert!(q.validate_invariants().is_ok());

        q.push(make_track("3"));
        assert_eq!(q.len(), 3);
        assert!(q.validate_invariants().is_ok());

        q.insert_next(make_track("4"));
        assert_eq!(q.len(), 4);
        assert!(q.validate_invariants().is_ok());
        assert_eq!(track_id(q.peek_next()), Some("4"));

        let mut empty_shuffled = AudioQueue::new();
        empty_shuffled.set_shuffle(true, 7);
        empty_shuffled.insert_next(make_track("solo"));
        assert!(empty_shuffled.validate_invariants().is_ok());
        assert_eq!(empty_shuffled.shuffle_order, vec![0]);

        empty_shuffled.current_index = None;
        empty_shuffled.insert_next(make_track("second"));
        assert!(empty_shuffled.validate_invariants().is_ok());
    }

    #[test]
    fn remove_updates_indices_and_handles_errors() {
        let mut q = AudioQueue::from_tracks(vec![
            make_track("0"),
            make_track("1"),
            make_track("2"),
            make_track("3"),
        ]);
        assert_eq!(
            q.remove(4),
            Err(PlaybackError::InvalidQueueIndex {
                requested: 4,
                queue_len: 4,
                recoverable: true,
            })
        );

        q.select(2).ok();
        let removed_before = q.remove(0);
        assert_eq!(
            removed_before.map(|t| t.id.external_id),
            Ok("0".to_string())
        );
        assert_eq!(q.current_index, Some(1));
        assert_eq!(track_id(q.current_track()), Some("2"));

        let removed_after = q.remove(2);
        assert_eq!(removed_after.map(|t| t.id.external_id), Ok("3".to_string()));
        assert_eq!(q.current_index, Some(1));

        let removed_current = q.remove(1);
        assert_eq!(
            removed_current.map(|t| t.id.external_id),
            Ok("2".to_string())
        );
        assert_eq!(q.current_index, Some(0));

        let removed_last = q.remove(0);
        assert_eq!(removed_last.map(|t| t.id.external_id), Ok("1".to_string()));
        assert!(q.is_empty());
        assert!(q.current_index.is_none());
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn remove_with_shuffle_and_none_current() {
        let mut q =
            AudioQueue::from_tracks(vec![make_track("0"), make_track("1"), make_track("2")]);
        q.set_shuffle(true, 99);
        assert!(q.remove(1).is_ok());
        assert!(q.validate_invariants().is_ok());

        q.current_index = None;
        assert!(q.remove(0).is_ok());
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn reorder_updates_items_current_index_and_shuffle() {
        let mut q = AudioQueue::from_tracks(vec![
            make_track("0"),
            make_track("1"),
            make_track("2"),
            make_track("3"),
        ]);
        assert_eq!(
            q.reorder(4, 0),
            Err(PlaybackError::InvalidQueueIndex {
                requested: 4,
                queue_len: 4,
                recoverable: true,
            })
        );
        assert_eq!(
            q.reorder(0, 4),
            Err(PlaybackError::InvalidQueueIndex {
                requested: 4,
                queue_len: 4,
                recoverable: true,
            })
        );
        assert!(q.reorder(1, 1).is_ok());

        q.select(1).ok();
        assert!(q.reorder(1, 3).is_ok());
        assert_eq!(q.current_index, Some(3));
        assert_eq!(track_id(q.current_track()), Some("1"));

        assert!(q.reorder(0, 2).is_ok());
        assert_eq!(q.current_index, Some(3));

        assert!(q.reorder(3, 0).is_ok());
        assert_eq!(q.current_index, Some(0));

        assert!(q.reorder(2, 0).is_ok());
        assert_eq!(q.current_index, Some(1));

        q.set_shuffle(true, 123);
        assert!(q.reorder(0, 3).is_ok());
        assert!(q.validate_invariants().is_ok());
    }

    #[test]
    fn select_valid_and_invalid() {
        let mut q = AudioQueue::from_tracks(vec![make_track("a"), make_track("b")]);
        assert_eq!(q.select(1).map(|t| t.id.external_id.as_str()), Ok("b"));
        assert_eq!(q.current_index, Some(1));
        assert_eq!(
            q.select(2),
            Err(PlaybackError::InvalidQueueIndex {
                requested: 2,
                queue_len: 2,
                recoverable: true,
            })
        );
    }

    #[test]
    fn navigation_repeat_off_one_all_without_shuffle() {
        let mut empty = AudioQueue::new();
        assert!(empty.next().is_none());
        assert!(empty.previous().is_none());
        assert!(empty.peek_next().is_none());

        let mut q =
            AudioQueue::from_tracks(vec![make_track("0"), make_track("1"), make_track("2")]);
        assert!(q.previous().is_none());
        assert_eq!(track_id(q.peek_next()), Some("1"));
        assert_eq!(track_id(q.next()), Some("1"));
        assert_eq!(track_id(q.next()), Some("2"));
        assert!(q.peek_next().is_none());
        assert!(q.next().is_none());
        assert_eq!(track_id(q.previous()), Some("1"));

        q.set_repeat_mode(RepeatMode::One);
        assert_eq!(track_id(q.peek_next()), Some("1"));
        assert_eq!(track_id(q.next()), Some("1"));
        assert_eq!(track_id(q.previous()), Some("1"));

        q.set_repeat_mode(RepeatMode::All);
        q.select(2).ok();
        assert_eq!(track_id(q.peek_next()), Some("0"));
        assert_eq!(track_id(q.next()), Some("0"));
        assert_eq!(track_id(q.previous()), Some("2"));

        q.current_index = None;
        assert_eq!(track_id(q.peek_next()), Some("0"));
        assert_eq!(track_id(q.previous()), Some("2"));
    }

    #[test]
    fn navigation_and_determinism_with_shuffle() {
        let tracks = vec![
            make_track("0"),
            make_track("1"),
            make_track("2"),
            make_track("3"),
        ];
        let mut q1 = AudioQueue::from_tracks(tracks.clone());
        let mut q2 = AudioQueue::from_tracks(tracks);
        q1.set_shuffle(true, 12345);
        q2.set_shuffle(true, 12345);
        assert_eq!(q1.shuffle_order, q2.shuffle_order);
        assert!(q1.validate_invariants().is_ok());

        let first_shuffled_idx = q1.shuffle_order.first().copied().unwrap_or(0);
        q1.select(first_shuffled_idx).ok();

        let mut visited = vec![first_shuffled_idx];
        while q1.next().is_some() {
            if let Some(idx) = q1.current_index {
                visited.push(idx);
            }
        }
        assert_eq!(visited, q1.shuffle_order);
        assert!(q1.peek_next().is_none());

        q1.set_repeat_mode(RepeatMode::All);
        assert_eq!(
            q1.peek_next().map(|t| t.id.external_id.as_str()),
            q1.items
                .get(first_shuffled_idx)
                .map(|t| t.id.external_id.as_str())
        );
        assert!(q1.next().is_some());
        assert_eq!(q1.current_index, Some(first_shuffled_idx));
        assert!(q1.previous().is_some());
        assert_eq!(q1.current_index, q1.shuffle_order.last().copied());
        assert!(q1.previous().is_some());

        q1.set_repeat_mode(RepeatMode::Off);
        q1.select(first_shuffled_idx).ok();
        assert!(q1.previous().is_none());

        q1.current_index = None;
        assert!(q1.peek_next().is_some());
        assert!(q1.previous().is_some());

        q1.set_shuffle(false, 0);
        assert!(!q1.shuffle_enabled);
        assert!(q1.shuffle_order.is_empty());
        assert!(q1.validate_invariants().is_ok());

        let mut single = AudioQueue::from_tracks(vec![make_track("only")]);
        single.set_shuffle(true, 0);
        assert_eq!(single.shuffle_order, vec![0]);
        assert!(single.validate_invariants().is_ok());
    }

    #[test]
    fn clear_and_validate_invariants_error_branches() {
        let mut q = AudioQueue::from_tracks(vec![make_track("a"), make_track("b")]);
        q.set_shuffle(true, 5);
        q.clear();
        assert!(q.is_empty());
        assert!(q.current_index.is_none());
        assert!(q.shuffle_order.is_empty());
        assert!(q.validate_invariants().is_ok());

        let bad_empty_cur = AudioQueue {
            items: Vec::new(),
            current_index: Some(0),
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        };
        assert!(matches!(
            bad_empty_cur.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        let bad_empty_shuffle = AudioQueue {
            items: Vec::new(),
            current_index: None,
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: vec![0],
        };
        assert!(matches!(
            bad_empty_shuffle.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        let bad_cur_oob = AudioQueue {
            items: vec![make_track("a")],
            current_index: Some(1),
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: false,
            shuffle_order: Vec::new(),
        };
        assert!(matches!(
            bad_cur_oob.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        let bad_shuffle_len = AudioQueue {
            items: vec![make_track("a"), make_track("b")],
            current_index: Some(0),
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: true,
            shuffle_order: vec![0],
        };
        assert!(matches!(
            bad_shuffle_len.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        let bad_shuffle_oob = AudioQueue {
            items: vec![make_track("a"), make_track("b")],
            current_index: Some(0),
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: true,
            shuffle_order: vec![0, 2],
        };
        assert!(matches!(
            bad_shuffle_oob.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));

        let bad_shuffle_dup = AudioQueue {
            items: vec![make_track("a"), make_track("b")],
            current_index: Some(0),
            repeat_mode: RepeatMode::Off,
            shuffle_enabled: true,
            shuffle_order: vec![0, 0],
        };
        assert!(matches!(
            bad_shuffle_dup.validate_invariants(),
            Err(PlaybackError::InternalInvariantViolation { .. })
        ));
    }
}
