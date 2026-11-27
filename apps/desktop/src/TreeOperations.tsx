import { useState } from "react";
import { errorText, label, request, type Item, type TreeEntry } from "./api";
import { Button, Modal } from "./components";

export interface TreeDestination {
  parent_id: string | null;
  anchor?: {id: string; side: "before" | "after"};
}

interface MovePreview {
  plan: string;
  workspace_revision: number;
  affected: {id: string; title: string; path: string[]; descendants: number}[];
  changes: {id: string; title: string; kind: string}[];
  inherited_count: number;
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
  const parents = tree.filter(({record}) => record.kind === "category" &&
    record.fields.role === (topics ? "direction" : "branch") &&
    !selected.has(record.id) && !ancestorIds(record.id,known).some(id => selected.has(id)));
  const [destination,setDestination] = useState<TreeDestination>(initial ?? {
    parent_id:roots.every(item=>item.scope_id===roots[0]?.scope_id) ? (roots[0]?.scope_id ?? null) : null,
  });
  const [preview,setPreview] = useState<MovePreview | null>(null);
  const [operation,setOperation] = useState("");
  const [busy,setBusy] = useState(false);
  const [failure,setFailure] = useState("");
  const [showChanges,setShowChanges] = useState(false);
  const anchor = destination.anchor && known.get(destination.anchor.id);
  const move = {...destination, ids:items.map(item => item.id)};

  async function prepare() {
    setBusy(true);setPreview(null);setFailure("");setShowChanges(false);
    try {
      setPreview(await request<MovePreview>(token,"category tree-move-preview",{move}));
      setOperation(crypto.randomUUID());
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }

  async function apply() {
    if (!preview || busy) return;
    setBusy(true);setFailure("");
    try {
      await request(token,"category tree-move-apply",{move,plan:preview.plan,
        expect_workspace_revision:preview.workspace_revision,operation_id:operation});
      onChanged();onClose();
    } catch (error) {setFailure(errorText(error));} finally {setBusy(false);}
  }

  return <Modal title="移动分类树节点" wide onClose={()=>{if(!busy)onClose();}}>
    {mixed ? <p className="inline-alert">分类与方向可一起移动。请单独选择要迁往其他主方向的具体选题。</p>
      : <label>{topics ? "目标主方向" : "目标上级分类"}<select value={destination.parent_id ?? ""} disabled={busy}
        onChange={event=>{setDestination({parent_id:event.target.value||null});setPreview(null);setFailure("");}}>
        <option value="">{topics ? "请选择主方向" : "工作区根目录"}</option>
        {parents.map(({record,depth})=><option key={record.id} value={record.id}>{`　`.repeat(Math.min(depth,7))}{label(record)}</option>)}
      </select></label>}
    {anchor && <p className="muted">放在 {label(anchor)} {destination.anchor?.side === "before" ? "之前" : "之后"}</p>}
    <div className="tree-move-candidates">
      {roots.map(item=><div key={item.id}>{label(item)}</div>)}
    </div>
    {items.length > roots.length && <p className="muted">其余 {items.length-roots.length} 个所选节点随上级一起移动。</p>}
    {preview && <section className="tree-move-preview" aria-label="移动影响">
      <h3>影响 {preview.changes.length} 条记录</h3>
      {preview.affected.map(item=><div className="diagnostic-row" key={item.id}>
        <strong>{item.title}</strong><small>{item.path.join(" / ")}{item.descendants>0 && ` · 含 ${item.descendants} 个下级节点`}</small>
      </div>)}
      <Button onClick={()=>setShowChanges(value=>!value)} aria-expanded={showChanges}>{showChanges ? "收起记录清单" : "查看受影响记录"}</Button>
      {showChanges && <ul className="tree-move-candidates">{preview.changes.map(item=>
        <li key={item.id}>{item.title || item.kind}</li>)}</ul>}
    </section>}
    {failure && <p className="form-error" role="alert">{failure}</p>}
    <div className="modal-actions">
      <Button onClick={onClose} disabled={busy}>取消</Button>
      <Button onClick={()=>void prepare()} disabled={busy||mixed||!roots.length||(topics&&!destination.parent_id)}>预览移动</Button>
      <Button variant="primary" onClick={()=>void apply()} disabled={busy||!preview}>确认移动</Button>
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
