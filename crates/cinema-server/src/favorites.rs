//! Per-title logical revisions. A missing record is a legacy favorite (revision zero).
//! Retain deletions indefinitely: an offline replica can reappear at any time.
use serde_json::{json, Map, Value};
use std::collections::HashSet;

fn cards(state: &Value) -> impl Iterator<Item = (&str, &Value)> {
    state
        .get("favorites")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item.get("id")?.as_str()?, item)))
        .filter(|(id, _)| !id.trim().is_empty())
}

// A concurrent delete wins a tie. Re-adding after observing it advances the revision.
fn stamp(entry: &Value) -> (u64, bool) {
    (
        entry["revision"].as_u64().unwrap_or(0),
        entry["deleted"].as_bool().unwrap_or(false),
    )
}

/// Reject damaged snapshots before overwriting a known-good local or remote list.
pub(super) fn valid(state: &Value) -> bool {
    let Some(list) = state["favorites"].as_array() else {
        return false;
    };
    let ids: HashSet<_> = cards(state).map(|(id, _)| id).collect();
    if cards(state).count() != list.len() || ids.len() != list.len() {
        return false;
    }
    let Some(entries) = state.get("favoriteVersions") else {
        return true; // v1 snapshots
    };
    entries.as_object().is_some_and(|versions| {
        versions.iter().all(|(id, entry)| {
            !id.trim().is_empty()
                && entry["revision"].as_u64().is_some_and(|r| r > 0 && r < u64::MAX)
                && entry["deleted"].as_bool() == Some(!ids.contains(id.as_str()))
        })
    })
}

pub(super) fn merge(base: &Value, incoming: &Value) -> (Vec<Value>, Map<String, Value>) {
    let mut versions = Map::new();
    for state in [base, incoming] {
        if let Some(entries) = state["favoriteVersions"].as_object() {
            for (id, entry) in entries {
                if versions.get(id).is_none_or(|old| stamp(entry) > stamp(old)) {
                    versions.insert(id.clone(), entry.clone());
                }
            }
        }
    }
    let mut seen = HashSet::new();
    let mut visible = Vec::new();
    for state in [incoming, base] {
        for (id, card) in cards(state) {
            let best = versions.get(id).map(stamp).unwrap_or_default();
            if !best.1 && stamp(&state["favoriteVersions"][id]) == best && seen.insert(id) {
                visible.push(card.clone());
            }
        }
    }
    (visible, versions)
}

/// An explicit user gesture changes only its own title, even from a stale player window.
pub(super) fn change(state: &mut Value, change: &Value) -> Result<(), &'static str> {
    let id = change
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or("缺少收藏 ID")?;
    let item = change.get("item").ok_or("缺少收藏操作")?;
    if !item.is_null() && item["id"].as_str() != Some(id) {
        return Err("收藏 ID 不匹配");
    }
    let (revision, was_deleted) = stamp(&state["favoriteVersions"][id]);
    let deleted = item.is_null();
    if deleted == was_deleted && (deleted || cards(state).any(|(key, _)| key == id)) {
        return Ok(());
    }
    let next = revision.checked_add(1).filter(|r| *r < u64::MAX).ok_or("收藏版本超限")?;
    state["favoriteVersions"][id] = json!({"revision": next, "deleted": deleted});
    let list = state["favorites"].as_array_mut().ok_or("本地收藏格式错误")?;
    list.retain(|v| v["id"].as_str() != Some(id));
    if !deleted {
        list.insert(0, item.clone());
    }
    Ok(())
}

/// Compatibility for clients that send an authoritative list instead of a single operation.
/// Never interpret absence from a WebDAV snapshot or progress update as deletion.
pub(super) fn replace_list(
    current: &Value,
    payload: &Value,
    next: &mut Value,
) -> Result<(), &'static str> {
    if !valid(payload) {
        return Err("收藏列表格式错误");
    }
    let keep: HashSet<_> = cards(payload).map(|(id, _)| id).collect();
    for (id, _) in cards(current) {
        if !keep.contains(id) {
            change(next, &json!({"id": id, "item": null}))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge_user_library_states as sync;

    fn edit(state: &mut Value, id: &str, add: bool) {
        let item = if add { json!({"id":id}) } else { Value::Null };
        change(state, &json!({"id":id, "item":item})).unwrap();
    }

    #[test]
    fn delete_survives_legacy_snapshot_stale_player_and_repeated_sync() {
        let old = json!({"favorites":[{"id":"a"},{"id":"b"}]});
        let mut local = old.clone();
        edit(&mut local, "a", false);
        let mut remote = old.clone();
        edit(&mut remote, "c", true);
        for _ in 0..3 {
            remote = sync(&remote, &local);
            local = sync(&remote, &old);
            assert_eq!(cards(&local).map(|(k, _)| k).collect::<Vec<_>>(), ["b", "c"]);
            assert!(remote["favoriteVersions"]["a"]["deleted"] == true);
        }
    }

    #[test]
    fn readd_beats_old_delete_then_new_delete_wins_on_all_devices() {
        let mut a = json!({"favorites":[{"id":"x"}]});
        edit(&mut a, "x", false);
        let mut b = a.clone();
        edit(&mut b, "x", true);
        for mut next in [sync(&a, &b), sync(&b, &a)] {
            assert_eq!(next["favorites"], b["favorites"]);
            edit(&mut next, "x", false);
            assert_eq!(sync(&b, &next)["favorites"],json!([]));
            assert_eq!(sync(&next, &b)["favorites"],json!([]));
        }
    }

    #[test]
    fn simultaneous_add_and_delete_favor_removal_and_preserve_other_titles() {
        let mut a = json!({"favorites":[]});
        let mut b = a.clone();
        edit(&mut a, "x", true);
        edit(&mut b, "x", false);
        edit(&mut b, "y", true);
        for merged in [sync(&a, &b), sync(&b, &a)] {
            assert_eq!(merged["favorites"],json!([{"id":"y"}]));
        }
    }

    #[test]
    fn damaged_snapshots_cannot_erase_or_poison_favorites() {
        let mut s = json!({"favorites": [{"id":"a"}]});
        assert!(valid(&s));
        edit(&mut s, "a", false);
        assert!(valid(&s));
        s["favoriteVersions"]["a"]["deleted"] = json!(false);
        assert!(!valid(&s));
        assert!(!valid(&json!({"favorites":[{}]})));
        assert!(!valid(&json!({"favorites":[],"favoriteVersions":{"a":1}})));
    }

    #[test]
    fn legacy_authoritative_clear_writes_deletions_but_progress_does_not() {
        let old = json!({"favorites":[{"id":"a"},{"id":"b"}]});
        let payload = json!({"favorites":[],"replace_favorites":true});
        let mut next = sync(&old, &payload);
        assert_eq!(next["favorites"],old["favorites"]);
        replace_list(&old, &payload, &mut next).unwrap();
        assert_eq!(sync(&old, &next)["favorites"],json!([]));
        assert_eq!(sync(&next, &old)["favorites"],json!([]));
    }
}
