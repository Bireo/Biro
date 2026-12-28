//! Proposed integration in core-storage. E: candidate only, not source tree.
//! Declare migration_core + migration_store modules (existing deps already present).
use crate::{db::LocalDatabase,StorageError};
use crate::migration_core::{Snapshot,Plan,plan_import,plan_rollback};
use rusqlite::{params,Connection,OptionalExtension,TransactionBehavior};
use serde_json::{json,Value};
const LIBRARY:&str="user_library_state_v1";
const SETTINGS:&str="user_preferences";
const RECEIPTS:&str="parallel_migration_receipts_v1";
fn read_setting(c:&Connection,key:&str,default:Value)->Result<Value,StorageError>{
 let raw:Option<String>=c.query_row("SELECT value_json FROM kv_settings WHERE key=?1",[key],|r|r.get(0)).optional()?;
 Ok(match raw {Some(raw)=>serde_json::from_str(&raw)?,None=>default})
}
fn read_state(c:&Connection)->Result<Snapshot,StorageError>{
 Ok(Snapshot{library:read_setting(c,LIBRARY,json!({"favorites":[],"continueWatching":[],"taste":{},"updatedAt":0}))?,
 preferences:read_setting(c,SETTINGS,json!({}))?,receipts:read_setting(c,RECEIPTS,json!({}))?})
}
fn write_setting(c:&Connection,key:&str,body:&Value)->Result<(),StorageError>{
 c.execute("INSERT OR REPLACE INTO kv_settings(key,value_json) VALUES(?1,?2)",params![key,serde_json::to_string(body)?])?;
 Ok(())
}
fn write_state(c:&Connection,s:&Snapshot)->Result<(),StorageError>{
 write_setting(c,LIBRARY,&s.library)?;write_setting(c,SETTINGS,&s.preferences)?;write_setting(c,RECEIPTS,&s.receipts)
}
impl LocalDatabase{
 pub fn import_parallel_migration(&self,package:&[u8],replace_preferences:bool)->Result<Plan,StorageError>{
  self.with_conn(|conn|{
   let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
   let current=read_state(&tx)?;
   let plan=plan_import(&current,package,replace_preferences).map_err(|e|StorageError::Sync(e.into()))?;
   if !plan.no_op{write_state(&tx,&plan.next)?}
   tx.commit()?;
   Ok(plan)
  })
 }
 pub fn list_parallel_migration_receipts(&self)->Result<Vec<Value>,StorageError>{
  self.with_conn(|conn|{
   let current=read_state(conn)?;
   let receipts=current.receipts.as_object().ok_or_else(||StorageError::Sync("invalid_local_receipts".into()))?;
   let mut out=Vec::with_capacity(receipts.len());
   for (digest,row) in receipts{
    let Some(summary)=row.get("summary").filter(|v|v.is_object()) else{return Err(StorageError::Sync("damaged_migration_receipt".into()));};
    let mut summary=summary.clone();
    summary["rollback_allowed"]=json!(plan_rollback(&current,digest).is_ok());
    out.push(summary);
   }
   Ok(out)
  })
 }
 pub fn rollback_parallel_migration(&self,digest:&str)->Result<(),StorageError>{
  self.with_conn(|conn|{
   let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
   let current=read_state(&tx)?;
   let restore=plan_rollback(&current,digest).map_err(|e|StorageError::Sync(e.into()))?;
   write_state(&tx,&restore)?;
   tx.commit()?;
   Ok(())
  })
 }
}
