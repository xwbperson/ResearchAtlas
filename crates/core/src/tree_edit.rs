use crate::batch::ensure_active;
use crate::journal::digest;
use crate::queries::{path_titles, sort_tree_children, tree_sort_order};
use crate::records::{active_children, record_page, require_record};
use crate::{Error, Kind, Record, RecordQuery, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TreeMoveRequest {
    ids: Vec<Uuid>,
    parent_id: Option<Uuid>,
    anchor: Option<Anchor>,
    #[serde(default)]
    unclassified: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Anchor {
    id: Uuid,
    side: Side,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Side {
    Before,
    After,
}

pub(crate) struct TreeMovePlan {
    pub(crate) batch: Value,
    pub(crate) token: String,
    pub(crate) affected: Vec<Value>,
    pub(crate) inherited_count: usize,
}

pub(crate) fn plan_tree_move(db: &Connection, request: &TreeMoveRequest) -> Result<TreeMovePlan> {
    let mut selected = HashSet::new();
    let mut rows = Vec::new();
    for &id in &request.ids {
        if selected.insert(id) {
            let record = require_record(db, id)?;
            ensure_active(&record)?;
            if !matches!(record.kind, Kind::Category | Kind::Topic) {
                return Err(Error::new("INVALID_INPUT", "请选择分类、方向或具体选题"));
            }
            rows.push(record);
        }
    }
    if rows.is_empty() {
        return Err(Error::new("INVALID_INPUT", "请选择要移动的对象"));
    }
    let mut moved = Vec::new();
    for row in rows {
        if !has_selected_ancestor(db, row.scope_id, &selected)? {
            moved.push(row);
        }
    }
    let kind = moved
        .first()
        .map(|row| row.kind)
        .ok_or_else(|| Error::new("WORKSPACE_CORRUPT", "找不到可移动的分类树节点"))?;
    if moved.iter().any(|row| row.kind != kind) {
        return Err(Error::new(
            "INVALID_PARENT",
            "分类与方向可以一起移动，具体选题需另选主方向",
        ));
    }
    let parent_id = if request.unclassified {
        if request.parent_id.is_some() || request.anchor.is_some() {
            return Err(Error::new("INVALID_TARGET", "请选择指定位置或未分类"));
        }
        crate::organize::existing_unclassified_destination(db, kind)?
    } else {
        request.parent_id
    };
    if let Some(parent_id) = parent_id {
        let parent = require_record(db, parent_id)?;
        ensure_active(&parent)?;
        if selected.contains(&parent.id) || has_selected_ancestor(db, parent.scope_id, &selected)? {
            return Err(Error::new("INVALID_PARENT", "不能移动到所选节点或其下级"));
        }
        let role = if kind == Kind::Topic {
            "direction"
        } else {
            "branch"
        };
        if parent.kind != Kind::Category || parent.role() != role {
            return Err(Error::new("INVALID_PARENT", "目标父级与所选对象类型不相容"));
        }
    } else if kind == Kind::Topic && !request.unclassified {
        return Err(Error::new("INVALID_PARENT", "具体选题需要一个主方向"));
    }

    let mut siblings = if request.unclassified && parent_id.is_none() {
        Vec::new()
    } else {
        siblings(db, kind, parent_id)?
    };
    sort_tree_children(&mut siblings);
    let original: Vec<_> = siblings.iter().map(|row| row.id).collect();
    siblings.retain(|row| !selected.contains(&row.id));
    let index = match &request.anchor {
        Some(anchor) => {
            let index = siblings
                .iter()
                .position(|row| row.id == anchor.id)
                .ok_or_else(|| {
                    Error::new("INVALID_PARENT", "排序参照须是目标位置的其他同级节点")
                })?;
            index + usize::from(matches!(anchor.side, Side::After))
        }
        None => siblings.len(),
    };
    let final_order: Vec<_> = siblings[..index]
        .iter()
        .chain(&moved)
        .chain(&siblings[index..])
        .collect();
    if final_order.iter().map(|row| row.id).eq(original) {
        return Err(Error::new("NO_CHANGES", "所选对象已经位于该位置"));
    }
    let previous = index.checked_sub(1).map(|i| tree_sort_order(&siblings[i]));
    let next = siblings.get(index).map(tree_sort_order);
    let orders = allocate_order(previous, next, moved.len());
    let operations: Vec<_> = if let Some(orders) = orders {
        moved
            .iter()
            .zip(orders)
            .map(|(row, order)| move_action(row, parent_id, order, request.unclassified))
            .collect()
    } else {
        final_order
            .into_iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let order = index as i64 * 10;
                (request.unclassified && parent_id.is_none()
                    || row.scope_id != parent_id
                    || tree_sort_order(row) != order)
                    .then(|| move_action(row, parent_id, order, request.unclassified))
            })
            .collect()
    };
    let (workspace, revision): (String, i64) = db.query_row(
        "SELECT workspace_id, revision FROM workspace_meta WHERE singleton=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let batch = json!({"expect_workspace_revision":revision,"operations":operations});
    let token = digest(&serde_json::to_vec(&json!([workspace, request, batch]))?);
    let affected = moved.iter().map(|row| {
        let descendants: i64 = db.query_row(
            "WITH RECURSIVE subtree(id) AS (
                 SELECT ?1 UNION SELECT r.id FROM records r JOIN subtree p ON r.scope_id=p.id
                 WHERE r.kind IN ('category','topic') AND r.deleted_at IS NULL
             ) SELECT COUNT(*) - 1 FROM subtree",
            [row.id.to_string()], |result| result.get(0),
        )?;
        Ok(json!({"id":row.id,"title":row.title(),"path":path_titles(db, row)?,"descendants":descendants}))
    }).collect::<Result<_>>()?;
    Ok(TreeMovePlan {
        batch,
        token,
        affected,
        inherited_count: selected.len() - moved.len(),
    })
}

fn siblings(db: &Connection, kind: Kind, parent: Option<Uuid>) -> Result<Vec<Record>> {
    if let Some(parent) = parent {
        return active_children(db, kind, parent);
    }
    let mut cursor = None;
    let mut result = Vec::new();
    loop {
        let page = record_page(
            db,
            RecordQuery {
                kind: Some(kind),
                root_only: true,
                include_archived: true,
                cursor,
                limit: Some(1000),
                ..Default::default()
            },
        )?;
        result.extend(page.items);
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(result);
        }
    }
}

fn has_selected_ancestor(
    db: &Connection,
    mut parent: Option<Uuid>,
    selected: &HashSet<Uuid>,
) -> Result<bool> {
    let mut visited = HashSet::new();
    while let Some(id) = parent {
        if selected.contains(&id) {
            return Ok(true);
        }
        if !visited.insert(id) {
            return Err(Error::new("WORKSPACE_CORRUPT", "分类树存在循环"));
        }
        parent = require_record(db, id)?.scope_id;
    }
    Ok(false)
}

fn allocate_order(previous: Option<i64>, next: Option<i64>, count: usize) -> Option<Vec<i64>> {
    let count = count as i128;
    let step = 10i128;
    let (start, step) = match (previous.map(i128::from), next.map(i128::from)) {
        (Some(previous), Some(next)) => {
            let gap = (next - previous) / (count + 1);
            if gap <= 0 {
                return None;
            }
            (previous + gap, gap)
        }
        (Some(previous), None) => (previous + step, step),
        (None, Some(next)) => (next - step * count, step),
        (None, None) => (0, step),
    };
    (0..count)
        .map(|index| i64::try_from(start + index * step).ok())
        .collect()
}

fn move_action(row: &Record, parent: Option<Uuid>, order: i64, unclassified: bool) -> Value {
    json!({"action":"move","id":row.id,"expect_revision":row.revision,
        "parent_id":if unclassified { None } else { parent },"sort_order":order,"unclassified":unclassified})
}
