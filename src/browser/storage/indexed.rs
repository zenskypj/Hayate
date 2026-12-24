//! Atomic IndexedDB snapshots. A writer commits only against the generation it
//! read. This also protects two independent renderer processes upgrading the
//! same database. No SQLite lock is held while a page runs event handlers.
use super::{
    Area, Connection, Failure, OptionalExtension, StorageResult, TransactionBehavior, decode,
    encode, params,
};

pub(crate) const QUOTA: usize = 32 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Operation {
    List,
    CacheRead,
    CacheWrite(Option<String>, String),
    Read(Vec<u16>),
    Commit {
        name: Vec<u16>,
        generation: Option<String>,
        value: Option<(u64, String)>,
    },
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub(crate) enum Answer {
    Names(Vec<(Vec<u16>, u64)>),
    Snapshot(Option<(String, String)>),
    Committed(String),
    Conflict,
}

pub(super) fn used_bytes(conn: &Connection, origin: &str) -> StorageResult<usize> {
    let count:i64=conn.query_row("SELECT COALESCE(SUM(length(name)+length(snapshot)+64),0) FROM indexed_storage WHERE origin=?1",[origin],|row|row.get(0))?;
    usize::try_from(count).map_err(|_| Failure::Unavailable)
}

impl Area {
    pub(crate) fn indexed_allowed(&self) -> bool {
        self.inbox.origin.as_ref() != "null"
    }
    pub(crate) fn indexed(&self, operation: Operation) -> StorageResult<Answer> {
        if !self.indexed_allowed() {
            return Err(Failure::Unavailable);
        }
        if let Some(remote) = &self.store.remote {
            return match remote(&self.inbox.origin, super::Operation::Indexed(operation))? {
                super::Answer::Indexed(value) => Ok(value),
                _ => Err(Failure::Unavailable),
            };
        }
        // IndexedDB names are UTF-16 byte strings. An odd length key
        // keeps Cache Storage separate while sharing quota and site clearing.
        let (cache, operation) = match operation {
            Operation::CacheRead => (true, Operation::Read(vec![])),
            Operation::CacheWrite(generation, data) => (
                true,
                Operation::Commit {
                    name: vec![],
                    generation,
                    value: Some((1, data)),
                },
            ),
            other => (false, other),
        };
        let key = |name: &[u16]| if cache { vec![1u8] } else { encode(name) };
        self.with_connection(|conn,origin|match operation{
            Operation::CacheRead | Operation::CacheWrite(..) => unreachable!(),
            Operation::List=>{
                let mut query=conn.prepare_cached("SELECT name,version FROM indexed_storage WHERE origin=?1 AND length(name)%2=0 ORDER BY rowid")?;
                let records=query.query_map([origin], |row|Ok((row.get::<_,Vec<u8>>(0)?,row.get::<_,String>(1)?)))?;
                let mut names=vec![];
                for record in records{
                    let (name,version)=record?;
                    names.push((decode(name)?,version.parse().map_err(|_|Failure::Unavailable)?));
                }
                Ok(Answer::Names(names))
            }
            Operation::Read(name)=>{
                let result=conn.query_row(
                    "SELECT generation,snapshot FROM indexed_storage WHERE origin=?1 AND name=?2 AND length(snapshot)<=?3",
                    params![origin,key(&name),QUOTA as i64],
                    |row|Ok((row.get::<_,String>(0)?,row.get::<_,Vec<u8>>(1)?))
                ).optional()?;
                Ok(Answer::Snapshot(match result{
                    Some((generation,bytes))=>Some((generation,String::from_utf8(bytes).map_err(|_|Failure::Unavailable)?)),
                    None=>None,
                }))
            }
            Operation::Commit{name,generation,value}=>{
                if name.len()>super::QUOTA/2 || value.as_ref().is_some_and(|(_,s)|s.len()>QUOTA){return Err(Failure::Quota)}
                let name=key(&name);
                let tx=conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let old=tx.query_row("SELECT generation,length(snapshot) FROM indexed_storage WHERE origin=?1 AND name=?2",params![origin,name],|row|Ok((row.get::<_,String>(0)?,row.get::<_,usize>(1)?))).optional()?;
                if old.as_ref().map(|(stamp,_)|stamp)!=generation.as_ref(){return Ok(Answer::Conflict)}
                let stamp=if let Some((version,data))=value{
                    if version==0{return Err(Failure::Unavailable)}
                    let old=old.map_or(0,|(_,size)|size+name.len()+64);
                    if used_bytes(&tx,origin)?.saturating_sub(old)+name.len()+64+data.len()>QUOTA{return Err(Failure::Quota)}
                    let stamp:String=tx.query_row("SELECT hex(randomblob(16))",[],|row|row.get(0))?;
                    tx.execute(
                        "INSERT INTO indexed_storage (origin,name,version,generation,snapshot,modified_at)
                         VALUES (?1,?2,?3,?4,?5,CAST(strftime('%s','now') AS INTEGER))
                         ON CONFLICT(origin,name) DO UPDATE SET version=excluded.version,generation=excluded.generation,
                         snapshot=excluded.snapshot, modified_at=excluded.modified_at",
                         params![origin,name,version.to_string(),stamp,data.as_bytes()])?;
                    stamp
                } else {
                    tx.execute("DELETE FROM indexed_storage WHERE origin=?1 AND name=?2",params![origin,name])?;
                    String::new()
                };
                tx.commit()?;
                Ok(Answer::Committed(stamp))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::storage::Store;
    use std::sync::Arc;
    #[test]
    fn cache_is_partitioned_and_invisible_to_database_names() {
        let store = Arc::new(Store::default());
        let area = |s: &str| Area::new(store.clone(), s.into(), s.into(), None);
        let a = area("https://a.example");
        let b = area("https://b.example");
        let write = Operation::CacheWrite(None, "snapshot".into());
        assert!(matches!(a.indexed(write), Ok(Answer::Committed(_))));
        assert!(matches!(
            b.indexed(Operation::CacheRead),
            Ok(Answer::Snapshot(None))
        ));
        assert!(matches!(a.indexed(Operation::List), Ok(Answer::Names(names)) if names.is_empty()));
        assert!(matches!(
            a.indexed(Operation::Read(vec![])),
            Ok(Answer::Snapshot(None))
        ));
        assert!(
            matches!(a.indexed(Operation::CacheRead), Ok(Answer::Snapshot(Some((_, s)))) if s == "snapshot")
        );
        store.clear_origin("https://a.example").unwrap();
        assert!(matches!(
            a.indexed(Operation::CacheRead),
            Ok(Answer::Snapshot(None))
        ));
    }

    #[test]
    fn atomic_commits_are_partitioned_and_site_clear_empties_both_apis() {
        let store = Arc::new(Store::default());
        let origin = "https://a.example";
        let area = |s: &str| Area::new(store.clone(), s.into(), s.into(), None);
        let a = area(origin);
        let b = area("https://b.example");
        let write = |generation| Operation::Commit {
            name: vec![0xd800],
            generation,
            value: Some((2, "state".into())),
        };
        let Answer::Committed(stamp) = a.indexed(write(None)).unwrap() else {
            panic!()
        };
        assert!(matches!(a.indexed(write(None)), Ok(Answer::Conflict)));
        assert!(matches!(b.indexed(Operation::List),Ok(Answer::Names(n)) if n.is_empty()));
        a.clear().unwrap();
        assert!(
            matches!(a.indexed(Operation::Read(vec![0xd800])),Ok(Answer::Snapshot(Some((s,v)))) if s==stamp && v=="state")
        );
        assert!(matches!(
            a.indexed(write(Some(stamp.clone()))),
            Ok(Answer::Committed(_))
        ));
        assert!(matches!(
            a.indexed(write(Some(stamp))),
            Ok(Answer::Conflict)
        ));
        a.set(&[1], &[2]).unwrap();
        assert!(a.usage().unwrap() > 64);
        store.clear_origin(origin).unwrap();
        assert_eq!(a.usage().unwrap(), 0);
        assert!(matches!(
            area("null").indexed(Operation::List),
            Err(Failure::Unavailable)
        ));
    }
}
