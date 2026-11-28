import { useState } from "react";
import { errorText, label, request, type Item, type TreeEntry } from "./api";
import { Button, Modal } from "./components";

export const UNCLASSIFIED_PARENT = "unclassified";

export function isUnclassifiedRoot(item:Item) {
  return item.kind==="category" && item.fields.role==="branch" && !item.scope_id &&
    label(item).trim().normalize("NFKC")==="未分类";
}

export interface TreeDestination {
  parent_id: string | null;
  anchor?: {id: string; side: "before" | "after"};
}

interface MovePreview {
  plan: string;
  workspace_revision: number;
}

export function ancestorIds(id: string, known: ReadonlyMap<string, Item>): string[] {
  const ancestors = new Set<string>();
  let parent = known.get(id)?.scope_id;
  while (parent && !ancestors.has(parent)) {
    ancestors.add(parent);
    parent = known.get(parent)?.scope_id;
  }
  return [...ancestors];
}

export function moveRoots(items: Item[], known: ReadonlyMap<string, Item>) {
  const ids = new Set(items.map(item => item.id));
  return items.filter(item => !ancestorIds(item.id, known).some(id => ids.has(id)));
}

export function TreeMoveDialog({token, items, tree, initial, onClose, onChanged}: {
  token:string; items:Item[]; tree:TreeEntry[]; initial?:TreeDestination; onClose:()=>void; onChanged:()=>void;
}) {
  const known = new Map(tree.map(({record}) => [record.id,record]));
  const roots = moveRoots(items, known);
  const topics = roots[0]?.kind === "topic";
  const mixed = roots.some(item => item.kind !== roots[0]?.kind);
  const selected = new Set(roots.map(item => item.id));
  const stagingRoot = tree.find(({record}) => isUnclassifiedRoot(record))?.record;
  const initialParent = initial ? initial.parent_id
    : roots.every(item=>item.scope_id===roots[0]?.scope_id) ? (roots[0]?.scope_id ?? null) : null;
  const parents = tree.filter(({record}) => record.kind === "category" &&
    record.fields.role === (topics ? "direction" : "branch") &&
    (record.id===initialParent || (topics
      ? !(record.scope_id===stagingRoot?.id && label(record).trim().normalize("NFKC")==="待归类选题")
      : !isUnclassifiedRoot(record))) &&
    !selected.has(record.id) && !ancestorIds(record.id,known).some(id => selected.has(id)));
  const [destination,setDestination] = useState<TreeDestination>(initial ?? {
    parent_id:initialParent,
  });
  const [busy,setBusy] = useState(false);
  const [failure,setFailure] = useState("");
  const anchor = destination.anchor && known.get(destination.anchor.id);
  const move = destination.parent_id===UNCLASSIFIED_PARENT
    ? {ids:items.map(item=>item.id),parent_id:null,unclassified:true}
    : {...destination,ids:items.map(item=>item.id)};

  async function apply() {
    if (busy||mixed||!roots.length||(topics&&!destination.parent_id)) return;
    setBusy(true);setFailure("");
    try {
      const checked=await request<MovePreview>(token,"category tree-move-preview",{move});
      await request(token,"category tree-move-apply",{move,plan:checked.plan,
        expect_workspace_revision:checked.workspace_revision,operation_id:crypto.randomUUID()});
      onChanged();onClose();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }

  return <Modal title="移动分类树节点" wide onClose={()=>{if(!busy)onClose();}}>
    {mixed ? <p className="inline-alert">分类与方向可一起移动。请单独选择要迁往其他主方向的具体选题。</p>
      : <label>{topics ? "目标主方向" : "目标上级分类"}<select value={destination.parent_id ?? ""} disabled={busy}
        onChange={event=>{setDestination({parent_id:event.target.value||null});setFailure("");}}>
        <option value="">{topics ? "请选择主方向" : "工作区根目录"}</option>
        <option value={UNCLASSIFIED_PARENT}>未分类</option>
        {parents.map(({record,depth})=><option key={record.id} value={record.id}>{`　`.repeat(Math.min(depth,7))}{label(record)}</option>)}
      </select></label>}
    {anchor && <p className="muted">放在 {label(anchor)} {destination.anchor?.side === "before" ? "之前" : "之后"}</p>}
    <div className="tree-move-candidates">
      {roots.map(item=><div key={item.id}>{label(item)}</div>)}
    </div>
    {items.length > roots.length && <p className="muted">其余 {items.length-roots.length} 个所选节点随上级一起移动。</p>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      <Button variant="primary" onClick={()=>void apply()} disabled={busy||mixed||!roots.length||(topics&&!destination.parent_id)}>移动</Button>
    </div>
  </Modal>;
}

export function TreeRenameDialog({token, item, onClose, onChanged}: {
  token:string;item:Item;onClose:()=>void;onChanged:()=>void;
}) {
  const [title,setTitle] = useState(label(item));
  const [busy,setBusy] = useState(false);
  const [failure,setFailure] = useState("");
  const valid = title.trim() && title.trim() !== label(item);
  async function save() {
    if (!valid || busy) return;
    setBusy(true);setFailure("");
    try {
      await request(token,"batch apply",{operations:[{action:"update",id:item.id,expect_revision:item.revision,fields:{title:title.trim()}}]});
      onChanged();onClose();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }
  return <Modal title="重命名节点" onClose={()=>{if(!busy)onClose();}}>
    <form onSubmit={event=>{event.preventDefault();void save();}}>
      <label>名称<input value={title} autoFocus onFocus={event=>event.target.select()}
        disabled={busy} onChange={event=>setTitle(event.target.value)}/></label>
      {failure && <p className="form-error" role="alert">{failure}</p>}
      <div className="modal-actions"><Button onClick={onClose} disabled={busy}>取消</Button>
        <Button type="submit" variant="primary" disabled={!valid||busy}>保存名称</Button></div>
    </form>
  </Modal>;
}
