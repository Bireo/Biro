//! Episode-keyed progress projection. Legacy watch_progress remains intact.
use crate::{db::LocalDatabase, StorageError};
use chrono::Utc;
use core_domain::{HlcTimestamp, OplogEntry};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

const ENTITY: &str = "episode_progress_v2";
const FIELD: &str = "record";
const MAX_POSITION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeProgressInput {
    pub media_id: String,
    pub episode_id: String,
    #[serde(default)]
    pub episode_index: Option<u32>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub session_id: String,
    pub event_seq: u64,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub selected_audio_track: Option<String>,
    #[serde(default)]
    pub selected_subtitle_track: Option<String>,
    #[serde(default)]
    pub timeline_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeProgressRecord {
    #[serde(flatten)]
    pub input: EpisodeProgressInput,
    pub revision: HlcTimestamp,
}

fn ident(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn optional_id(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(|v| ident(v, 256) && !v.contains("://"))
}

fn validate(input: &EpisodeProgressInput) -> Result<(), StorageError> {
    if !ident(&input.media_id, 512) || !ident(&input.episode_id, 512)
        || !ident(&input.session_id, 128) || input.event_seq == 0
        || input.event_seq > i64::MAX as u64 || input.position_ms > MAX_POSITION_MS
        || input.duration_ms > MAX_POSITION_MS
        || !optional_id(&input.selected_audio_track)
        || !optional_id(&input.selected_subtitle_track)
        || !optional_id(&input.timeline_revision)
    {
        return Err(StorageError::Sync("invalid episode progress event".into()));
    }
    if input.duration_ms > 0 && input.position_ms > input.duration_ms {
        return Err(StorageError::Sync("episode position exceeds duration".into()));
    }
    Ok(())
}

fn validate_record(record: &EpisodeProgressRecord) -> Result<(), StorageError> {
    validate(&record.input)?;
    let revision = &record.revision;
    let now = Utc::now().timestamp_millis().max(0) as u64;
    if !ident(&revision.device_id, 128) || revision.physical_ms == 0
        || revision.physical_ms > now.saturating_add(24 * 3600 * 1000) {
        return Err(StorageError::Sync("invalid remote episode progress version".into()));
    }
    Ok(())
}

fn entity_id(input: &EpisodeProgressInput) -> Result<String, StorageError> {
    Ok(serde_json::to_string(&[&input.media_id, &input.episode_id])?)
}

fn current(tx: &Transaction<'_>, media_id: &str, episode_id: &str) -> Result<Option<EpisodeProgressRecord>, StorageError> {
    let value: Option<String> = tx.query_row(
        "SELECT payload_json FROM episode_progress WHERE media_id=?1 AND episode_id=?2",
        params![media_id, episode_id], |row| row.get(0)
    ).optional()?;
    Ok(value.map(|v| serde_json::from_str(&v)).transpose()?)
}

fn put_record(tx: &Transaction<'_>, record: &EpisodeProgressRecord) -> Result<(), StorageError> {
    let p = &record.input;
    let r = &record.revision;
    tx.execute(
        "INSERT INTO episode_progress(media_id,episode_id,payload_json,hlc_physical_ms,hlc_logical,hlc_device_id)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(media_id,episode_id) DO UPDATE SET payload_json=excluded.payload_json,
         hlc_physical_ms=excluded.hlc_physical_ms, hlc_logical=excluded.hlc_logical, hlc_device_id=excluded.hlc_device_id",
        params![p.media_id,p.episode_id,serde_json::to_string(record)?,r.physical_ms as i64,r.logical as i64,r.device_id],
    )?;
    // A versioned removal invalidates every previously opened local session
    // for this episode. Only a fresh deliberate playback session may re-add it.
    if p.deleted {
        tx.execute("UPDATE episode_progress_sessions SET active=0 WHERE media_id=?1 AND episode_id=?2",
            params![p.media_id,p.episode_id])?;
    }
    Ok(())
}

/// Called from the same transaction that materializes a remote oplog entry.
/// Old entity types continue to use their previous projections.
pub(crate) fn apply_episode_oplog(tx: &Transaction<'_>, entry: &OplogEntry) -> Result<(), StorageError> {
    if entry.entity_type != ENTITY { return Ok(()); }
    let record: EpisodeProgressRecord = serde_json::from_value(entry.value.clone())?;
    validate_record(&record)?;
    if entry.field != FIELD || entry.entity_id != entity_id(&record.input)?
        || record.revision != entry.hlc || entry.deleted != record.input.deleted
    {
        return Err(StorageError::Sync("invalid remote episode progress version".into()));
    }
    if current(tx, &record.input.media_id, &record.input.episode_id)?
        .is_none_or(|old| old.revision < record.revision) {
        put_record(tx, &record)?;
    }
    Ok(())
}

impl LocalDatabase {
    /// Persistent pseudonymous installation identity for version tie-breaking.
    /// Do not reuse static platform/device display IDs or collect hardware IDs.
    pub fn episode_progress_install_id(&self) -> Result<String, StorageError> {
        const KEY: &str = "episode_progress_install_id_v1";
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let raw: Option<String> = tx.query_row(
                "SELECT value_json FROM kv_settings WHERE key=?1", params![KEY], |row| row.get(0)
            ).optional()?;
            if let Some(raw) = raw {
                let id: String = serde_json::from_str(&raw)?;
                uuid::Uuid::parse_str(&id).map_err(|_| StorageError::Sync("invalid persisted episode installation id".into()))?;
                return Ok(id);
            }
            let id = uuid::Uuid::new_v4().to_string();
            tx.execute("INSERT INTO kv_settings(key,value_json) VALUES(?1,?2)",
                params![KEY,serde_json::to_string(&id)?])?;
            tx.commit()?;
            Ok(id)
        })
    }

    /// Save an explicit local event and its sync oplog in a single atomic transaction.
    /// Known retired sessions and repeated/out-of-order sequence numbers cannot
    /// overwrite a newer viewing session. Explicit backward seeks remain valid.
    pub fn save_episode_progress(&self, input: EpisodeProgressInput, device_id: &str)
        -> Result<EpisodeProgressRecord, StorageError> {
        validate(&input)?;
        if !ident(device_id, 128) { return Err(StorageError::Sync("invalid device id".into())); }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let old = current(&tx, &input.media_id, &input.episode_id)?;
            let session: Option<(i64,i64)> = tx.query_row(
                "SELECT last_seq,active FROM episode_progress_sessions
                 WHERE media_id=?1 AND episode_id=?2 AND device_id=?3 AND session_id=?4",
                params![input.media_id,input.episode_id,device_id,input.session_id],
                |row| Ok((row.get(0)?,row.get(1)?))
            ).optional()?;
            if let Some((seq,active)) = session {
                if active == 0 || input.event_seq <= seq as u64 {
                    if let Some(old) = old.as_ref().filter(|r| r.input == input && r.revision.device_id == device_id) {
                        return Ok(old.clone());
                    }
                    return Err(StorageError::Sync("stale episode playback event".into()));
                }
            } else {
                // A new playback session cannot be inferred from a late suffix of
                // a previously unknown session. The first event opens the session.
                if input.event_seq != 1 {
                    return Err(StorageError::Sync("new episode session must start at sequence 1".into()));
                }
                tx.execute(
                    "UPDATE episode_progress_sessions SET active=0
                     WHERE media_id=?1 AND episode_id=?2 AND device_id=?3",
                    params![input.media_id,input.episode_id,device_id]
                )?;
            }
            // Derive the clock from persisted local AND remote progress, so an
            // acknowledged observation advances causality even after restart.
            let last: Option<HlcTimestamp> = tx.query_row(
                "SELECT hlc_physical_ms,hlc_logical,hlc_device_id FROM episode_progress
                 ORDER BY hlc_physical_ms DESC, hlc_logical DESC, hlc_device_id DESC LIMIT 1",
                [], |row| Ok(HlcTimestamp { physical_ms: row.get::<_,i64>(0)?.max(0) as u64,
                    logical: row.get::<_,i64>(1)?.max(0) as u32, device_id: row.get(2)? })
            ).optional()?;
            let mut revision = HlcTimestamp::now(device_id, last.as_ref());
            if let Some(last) = last.as_ref() {
                if revision <= *last {
                    revision.physical_ms = last.physical_ms.checked_add(1)
                        .ok_or_else(|| StorageError::Sync("progress clock overflow".into()))?;
                    revision.logical = 0;
                }
            }
            // SQLite stores non-negative, bounded values.
            if revision.physical_ms > i64::MAX as u64 { return Err(StorageError::Sync("progress clock out of bounds".into())); }
            let record = EpisodeProgressRecord { input, revision };
            let p = &record.input;
            let r = &record.revision;
            tx.execute(
                "INSERT INTO episode_progress_sessions(media_id,episode_id,device_id,session_id,last_seq,active)
                 VALUES(?1,?2,?3,?4,?5,1)
                 ON CONFLICT(media_id,episode_id,device_id,session_id)
                 DO UPDATE SET last_seq=excluded.last_seq,active=1",
                params![p.media_id,p.episode_id,device_id,p.session_id,p.event_seq as i64]
            )?;
            put_record(&tx, &record)?;
            let id = entity_id(p)?;
            let value = serde_json::to_string(&record)?;
            let deleted = if p.deleted { 1i64 } else { 0i64 };
            tx.execute(
                "INSERT INTO oplog(op_id,entity_type,entity_id,field,value_json,hlc_physical_ms,
                    hlc_logical,hlc_device_id,deleted,synced) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,0)",
                params![uuid::Uuid::new_v4().to_string(),ENTITY,id,FIELD,value,
                    r.physical_ms as i64,r.logical as i64,r.device_id,deleted]
            )?;
            tx.execute(
                "INSERT INTO lww_state(entity_type,entity_id,field,value_json,hlc_physical_ms,hlc_logical,hlc_device_id,deleted)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET value_json=excluded.value_json,
                 hlc_physical_ms=excluded.hlc_physical_ms,hlc_logical=excluded.hlc_logical,
                 hlc_device_id=excluded.hlc_device_id,deleted=excluded.deleted",
                params![ENTITY,id,FIELD,value,r.physical_ms as i64,r.logical as i64,r.device_id,deleted]
            )?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn get_episode_progress(&self, media_id: &str, episode_id: &str) -> Result<Option<EpisodeProgressRecord>, StorageError> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn.query_row(
                "SELECT payload_json FROM episode_progress WHERE media_id=?1 AND episode_id=?2",
                params![media_id,episode_id], |row| row.get(0)
            ).optional()?;
            Ok(raw.map(|v| serde_json::from_str(&v)).transpose()?)
        })
    }

    /// Atomic union by episode and version, used by compatible JSON snapshot
    /// sync and backup import. Missing records (including a legacy snapshot)
    /// never delete local state. A deletion is an explicit versioned tombstone.
    pub fn merge_episode_progress_records(&self, records: Vec<EpisodeProgressRecord>) -> Result<usize, StorageError> {
        let mut ids = HashSet::new();
        for record in &records {
            validate_record(record)?;
            if !ids.insert((&record.input.media_id, &record.input.episode_id)) {
                return Err(StorageError::Sync("duplicate episode key in progress snapshot".into()));
            }
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut changed = 0;
            for record in &records {
                let p = &record.input;
                let r = &record.revision;
                if let Some(old) = current(&tx, &p.media_id, &p.episode_id)? {
                    if old.revision == *r {
                        if old != *record {
                            return Err(StorageError::Sync("conflicting episode payload for same revision".into()));
                        }
                        continue;
                    }
                    if old.revision > *r { continue; }
                }
                put_record(&tx, record)?;
                let id = entity_id(p)?;
                let value = serde_json::to_string(record)?;
                let deleted = if p.deleted { 1i64 } else { 0i64 };
                let digest = hex::encode(Sha256::digest(value.as_bytes()));
                let op_id = format!("episode-snapshot-{digest}");
                tx.execute(
                    "INSERT OR IGNORE INTO oplog(op_id,entity_type,entity_id,field,value_json,hlc_physical_ms,
                     hlc_logical,hlc_device_id,deleted,synced) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,1)",
                    params![op_id,ENTITY,id,FIELD,value,r.physical_ms as i64,r.logical as i64,r.device_id,deleted]
                )?;
                tx.execute(
                    "INSERT INTO lww_state(entity_type,entity_id,field,value_json,hlc_physical_ms,hlc_logical,hlc_device_id,deleted)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                     ON CONFLICT(entity_type,entity_id,field) DO UPDATE SET value_json=excluded.value_json,
                     hlc_physical_ms=excluded.hlc_physical_ms,hlc_logical=excluded.hlc_logical,
                     hlc_device_id=excluded.hlc_device_id,deleted=excluded.deleted",
                    params![ENTITY,id,FIELD,value,r.physical_ms as i64,r.logical as i64,r.device_id,deleted]
                )?;
                changed += 1;
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    /// Returns tombstones as well as visible records so old devices can reconcile.
    pub fn list_episode_progress(&self, media_id: Option<&str>) -> Result<Vec<EpisodeProgressRecord>, StorageError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT payload_json FROM episode_progress WHERE (?1 IS NULL OR media_id=?1)
                 ORDER BY hlc_physical_ms DESC,hlc_logical DESC,hlc_device_id DESC,media_id,episode_id")?;
            let rows = stmt.query_map(params![media_id], |row| row.get::<_,String>(0))?;
            let mut out = Vec::new();
            for row in rows { out.push(serde_json::from_str(&row?)?); }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_position_write_preserves_tracks_without_cross_episode_projection() {
        let db=LocalDatabase::open_in_memory().unwrap();
        let first=core_domain::WatchProgress{media_id:"series-self-made".into(),position_ms:5_000,duration_ms:100_000,completed:false,
            selected_audio_track:Some("legacy-audio".into()),selected_subtitle_track:Some("legacy-subtitle".into()),updated_at:Utc::now()};
        db.upsert_watch_progress(&first).unwrap();
        let mut ep1=input("ep1","s1",1,10_000);ep1.selected_audio_track=Some("remux:2".into());ep1.selected_subtitle_track=Some("embedded:4".into());ep1.timeline_revision=Some(format!("source-v2:{}","a".repeat(64)));
        let mut ep2=input("ep2","s2",1,20_000);ep2.selected_audio_track=Some("remux:1".into());ep2.selected_subtitle_track=Some("embedded:3".into());ep2.timeline_revision=Some(format!("source-v2:{}","b".repeat(64)));
        let r1=db.save_episode_progress(ep1,"device-a").unwrap();let r2=db.save_episode_progress(ep2,"device-a").unwrap();
        let mut update=first.clone();update.position_ms=33_000;update.selected_audio_track=None;update.selected_subtitle_track=None;
        db.upsert_legacy_watch_position(&update).unwrap();
        let stored=db.get_watch_progress("series-self-made").unwrap().unwrap();assert_eq!(stored.position_ms,33_000);assert_eq!(stored.selected_audio_track,first.selected_audio_track);assert_eq!(stored.selected_subtitle_track,first.selected_subtitle_track);
        assert_eq!(db.get_episode_progress("series-self-made","ep1").unwrap(),Some(r1));
        assert_eq!(db.get_episode_progress("series-self-made","ep2").unwrap(),Some(r2));
        // A new legacy row cannot borrow tracks from any episode (or from a
        // caller-supplied track without source identity).
        update.media_id="different-media".into();update.selected_audio_track=Some("unscoped".into());
        db.upsert_legacy_watch_position(&update).unwrap();let empty=db.get_watch_progress("different-media").unwrap().unwrap();assert!(empty.selected_audio_track.is_none()&&empty.selected_subtitle_track.is_none());
    }

    fn input(ep: &str, session: &str, seq: u64, pos: u64) -> EpisodeProgressInput {
        EpisodeProgressInput { media_id: "series-self-made".into(), episode_id: ep.into(),
            episode_index: None, position_ms: pos, duration_ms: 100_000, session_id: session.into(),
            event_seq: seq, completed: false, deleted: false, selected_audio_track: None,
            selected_subtitle_track: None, timeline_revision: None }
    }

    #[test]
    fn installation_id_is_persistent_unique_and_breaks_same_clock_ties() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("episode-test.sqlite");
        let a = LocalDatabase::open(&path).unwrap();
        let first = a.episode_progress_install_id().unwrap();
        assert_eq!(a.episode_progress_install_id().unwrap(), first);
        drop(a);
        let reopened = LocalDatabase::open(&path).unwrap();
        assert_eq!(reopened.episode_progress_install_id().unwrap(), first);
        let b = LocalDatabase::open_in_memory().unwrap();
        let second = b.episode_progress_install_id().unwrap();
        assert_ne!(first, second);
        let v1 = HlcTimestamp { physical_ms: 12345, logical: 0, device_id: first };
        let v2 = HlcTimestamp { physical_ms: 12345, logical: 0, device_id: second };
        assert_ne!(v1.cmp(&v2), std::cmp::Ordering::Equal);
    }

    #[test]
    fn snapshot_merge_is_atomic_and_legacy_absence_never_erases_tombstones() {
        let a = LocalDatabase::open_in_memory().unwrap();
        let b = LocalDatabase::open_in_memory().unwrap();
        let old = a.save_episode_progress(input("5","a",1,65_000),"A").unwrap();
        let second = a.save_episode_progress(input("2","other",1,12_000),"A").unwrap();
        assert_eq!(b.merge_episode_progress_records(a.list_episode_progress(None).unwrap()).unwrap(),2);
        let updated = b.save_episode_progress(input("5","b",1,10_000),"B").unwrap();
        a.merge_episode_progress_records(b.list_episode_progress(None).unwrap()).unwrap();
        assert_eq!(a.get_episode_progress("series-self-made","5").unwrap().unwrap(),updated);
        let mut tomb = input("5","delete",1,0); tomb.deleted=true;
        let tombstone = a.save_episode_progress(tomb,"A").unwrap();
        b.merge_episode_progress_records(a.list_episode_progress(None).unwrap()).unwrap();
        // The already-open offline viewing session must not resurrect a tombstone
        // after learning of another device's deletion.
        assert!(b.save_episode_progress(input("5","b",2,50_000),"B").is_err());
        b.merge_episode_progress_records(vec![old, second]).unwrap();
        b.merge_episode_progress_records(Vec::new()).unwrap();
        assert_eq!(b.get_episode_progress("series-self-made","5").unwrap().unwrap(),tombstone);
        assert!(!b.get_episode_progress("series-self-made","2").unwrap().unwrap().input.deleted);
        let mut bad = tombstone.clone(); bad.input.position_ms=10;
        let third = a.save_episode_progress(input("3","new",1,5_000),"A").unwrap();
        assert!(b.merge_episode_progress_records(vec![third,bad]).is_err());
        assert!(b.get_episode_progress("series-self-made","3").unwrap().is_none());
        assert!(b.list_episode_progress(None).unwrap().iter().any(|r| r.input.deleted));
    }

    #[test]
    fn episode_projection_session_order_backward_seek_and_remote_tombstone() {
        let a = LocalDatabase::open_in_memory().unwrap();
        let b = LocalDatabase::open_in_memory().unwrap();
        a.save_episode_progress(input("1","a",1,50_000),"device-a").unwrap();
        a.save_episode_progress(input("2","b",1,10_000),"device-a").unwrap();
        a.save_episode_progress(input("1","a",2,20_000),"device-a").unwrap();
        let active = a.save_episode_progress(input("1","c",1,22_000),"device-a").unwrap();
        assert!(a.save_episode_progress(input("1","a",3,90_000),"device-a").is_err());
        assert!(a.save_episode_progress(input("1","c",1,30_000),"device-a").is_err());
        assert_eq!(a.save_episode_progress(active.input.clone(),"device-a").unwrap(),active);
        let mut deletion = input("1","c",2,0); deletion.deleted=true;
        a.save_episode_progress(deletion,"device-a").unwrap();
        let ops = a.pending_oplog_entries().unwrap();
        for op in &ops { b.apply_oplog_entry(op,true).unwrap(); }
        assert!(b.get_episode_progress("series-self-made","1").unwrap().unwrap().input.deleted);
        assert_eq!(b.get_episode_progress("series-self-made","2").unwrap().unwrap().input.position_ms,10_000);
        // Old and duplicate events cannot resurrect a deletion.
        for op in ops.iter().rev() { b.apply_oplog_entry(op,true).unwrap(); }
        assert!(b.get_episode_progress("series-self-made","1").unwrap().unwrap().input.deleted);
        let new = b.save_episode_progress(input("1","new",1,5_000),"device-b").unwrap();
        assert!(!new.input.deleted);
        assert!(new.revision > a.get_episode_progress("series-self-made","1").unwrap().unwrap().revision);
    }
}
