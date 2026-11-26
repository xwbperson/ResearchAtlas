use crate::diagnostics::parse_id;
use crate::records::{record_by_id, require_record};
use crate::{Error, Kind, Record, Result, Workspace};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphQuery {
    pub root: Uuid,
    pub hops: Option<u8>,
    pub limit: Option<u16>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub include_attachments: bool,
    #[serde(default)]
    pub relation_types: BTreeSet<String>,
}

impl Workspace {
    pub fn research_graph(&self, query: GraphQuery) -> Result<Value> {
        let hops = query.hops.unwrap_or(2).clamp(1, 3);
        let limit = usize::from(query.limit.unwrap_or(200).clamp(1, 1000));
        self.read(|db,_|{
            let origin=require_record(db,query.root)?;
            if !visible(&origin,&query) {return Err(Error::new("INVALID_INPUT","请选择可见的科研对象"));}
            let mut nodes=BTreeMap::from([(origin.id,(0,origin))]);
            let mut nearby=VecDeque::from([(query.root,0)]);
            let mut hidden=HashSet::new();
            let mut edges=BTreeMap::new();
            while let Some((parent,depth))=nearby.pop_front(){
                for link in edges_at(db,parent)? {
                    let relation=link.fields.get("relation_type").and_then(Value::as_str).unwrap_or_default();
                    if !query.relation_types.is_empty()&&!query.relation_types.contains(relation){continue;}
                    let (Some(from),Some(to))=(link.identifier("from_id")?,link.identifier("to_id")?) else{continue;};
                    let other=if from==parent{to}else{from};
                    if !nodes.contains_key(&other) {
                        if depth>=hops {continue;}
                        let Some(target)=record_by_id(db,other)?.filter(|item|visible(item,&query)) else{continue;};
                        if nodes.len()==limit {hidden.insert(other);continue;}
                        nodes.insert(other,(depth+1,target));
                        nearby.push_back((other,depth+1));
                    }
                    edges.insert(link.id,json!({"id":link.id,"from":from,"to":to,"kind":relation,"note":link.fields.get("note")}));
                }
            }
            Ok(json!({
                "nodes":nodes.into_values().map(|(depth,record)|json!({"depth":depth,"record":record})).collect::<Vec<_>>(),
                "edges":edges.into_values().collect::<Vec<_>>(),"hidden":hidden.len(),"root":query.root,
            }))
        })
    }
}

fn visible(record: &Record, query: &GraphQuery) -> bool {
    record.deleted_at.is_none()
        && (query.include_archived || record.archived_at.is_none())
        && (matches!(
            record.kind,
            Kind::Category | Kind::Topic | Kind::Reference | Kind::Resource | Kind::Section
        ) || (query.include_attachments && record.kind == Kind::Attachment))
}

fn edges_at(db: &Connection, id: Uuid) -> Result<Vec<Record>> {
    let mut statement=db.prepare_cached(
        "SELECT id FROM records WHERE kind='relation' AND deleted_at IS NULL AND scope_id=?1
         UNION SELECT id FROM records WHERE kind='relation' AND deleted_at IS NULL AND json_extract(fields,'$.to_id')=?1",
    )?;
    let ids = statement.query_map(params![id.to_string()], |row| row.get::<_, String>(0))?;
    ids.map(|id| require_record(db, parse_id(&id?)?)).collect()
}
