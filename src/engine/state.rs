//! Folder states: comparing two of them, and replaying changes over one.

use crate::model::{Change, State};

/// Every difference between two states, sorted by path.
pub fn diff_states(before: &State, after: &State) -> Vec<Change> {
    let mut changes = Vec::new();
    for (path, entry) in after {
        if before.get(path) != Some(entry) {
            changes.push(Change {
                path: path.clone(),
                before: before.get(path).cloned(),
                after: Some(entry.clone()),
            });
        }
    }
    for (path, entry) in before {
        if !after.contains_key(path) {
            changes.push(Change {
                path: path.clone(),
                before: Some(entry.clone()),
                after: None,
            });
        }
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

pub(super) fn apply_forward(state: &mut State, changes: &[Change]) {
    for change in changes {
        match &change.after {
            Some(entry) => {
                state.insert(change.path.clone(), entry.clone());
            }
            None => {
                state.remove(&change.path);
            }
        }
    }
}

pub(super) fn apply_backward(state: &mut State, changes: &[Change]) {
    for change in changes.iter().rev() {
        match &change.before {
            Some(entry) => {
                state.insert(change.path.clone(), entry.clone());
            }
            None => {
                state.remove(&change.path);
            }
        }
    }
}

pub(super) fn matches_filter(rel: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|prefix| {
        if prefix.is_empty() {
            return true;
        }
        let (path, prefix) = if cfg!(windows) {
            (rel.to_lowercase(), prefix.to_lowercase())
        } else {
            (rel.to_string(), prefix.clone())
        };
        path == prefix
            || path
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}
