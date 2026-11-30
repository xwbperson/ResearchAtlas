import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type DragEvent, type KeyboardEvent, type PointerEvent } from "react";
import { ChevronDown, ChevronRight, FileText, Folder, Inbox, Plus, Target } from "lucide-react";
import { label, type Item, type TreeEntry } from "./api";
import { Button, Pagination } from "./components";
import { ancestorIds, isUnclassifiedRoot, moveRoots, UNCLASSIFIED_PARENT, type TreeDestination } from "./TreeOperations";
import { treePathLabels } from "./treePaths";

const treeMime = "application/x-researchatlas-node";
const minWidth = 170;
const maxWidth = 470;
const searchPageSize = 200;
const treeOverscan = 12;

function loadPreference(key:string):unknown {
  try { return JSON.parse(localStorage.getItem(key) ?? "null"); } catch {return null;}
}

function storePreference(key:string, value:unknown) {
  try {localStorage.setItem(key,JSON.stringify(value));} catch { /* Preferences are optional. */ }
}

export function useTreeWidth(workspaceId:string) {
  const key = `researchatlas.tree.width.${workspaceId}`;
  const clamp = (value:number) => Math.max(minWidth,Math.min(maxWidth,Math.round(value)));
  const [width,setWidth] = useState<number|null>(() => {
    const saved = loadPreference(key);
    return typeof saved === "number" && Number.isFinite(saved) ? clamp(saved) : null;
  });
  const drag = useRef<{x:number;width:number;pointer:number} | null>(null);
  const currentWidth = (handle:HTMLElement) => width ?? handle.previousElementSibling?.getBoundingClientRect().width ?? 240;
  const onPointerDown = (event:PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    drag.current = {x:event.clientX,width:currentWidth(event.currentTarget),pointer:event.pointerId};
    event.currentTarget.setPointerCapture(event.pointerId);
  };
  const onPointerMove = (event:PointerEvent<HTMLDivElement>) => {
    const active=drag.current;
    if (active?.pointer===event.pointerId) setWidth(clamp(active.width + event.clientX - active.x));
  };
  const onPointerUp = (event:PointerEvent<HTMLDivElement>) => {
    drag.current=null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
  };
  const onKeyDown = (event:KeyboardEvent<HTMLDivElement>) => {
    const actual = currentWidth(event.currentTarget);
    const next = {"ArrowLeft":actual-16,"ArrowRight":actual+16,"Home":minWidth,"End":maxWidth}[event.key];
    if (next === undefined) return;
    event.preventDefault();setWidth(clamp(next));
  };
  useEffect(()=>{if(width!==null)storePreference(key,width);},[key,width]);
  return {width, separator:{onPointerDown,onPointerMove,onPointerUp,onPointerCancel:onPointerUp,onKeyDown,
    onLostPointerCapture:()=>{drag.current=null;}}};
}

function byParent(tree:TreeEntry[]) {
  const result = new Map<string|null,Item[]>();
  for(const {record} of tree) {
    const siblings=result.get(record.scope_id)??[];
    siblings.push(record);result.set(record.scope_id,siblings);
  }
  return result;
}

function searchText(value: string) {
  return value.trim().normalize("NFKC").toLocaleLowerCase();
}

function revealTreeRow(viewport: HTMLElement, row: HTMLElement) {
  const bounds = viewport.getBoundingClientRect();
  const rowBounds = row.getBoundingClientRect();
  const pinned = viewport.querySelector<HTMLElement>(".tree-unclassified");
  const top = bounds.top + (row === pinned ? 0 : pinned?.getBoundingClientRect().height ?? 0);
  if (rowBounds.top < top) viewport.scrollTop -= top - rowBounds.top;
  else if (rowBounds.bottom > bounds.bottom) viewport.scrollTop += rowBounds.bottom - bounds.bottom;
}

export function treeIcon(record:Item) {
  return record.kind==="topic"?FileText:record.fields.role==="direction"?Target:Folder;
}

type DropPlacement = "inside" | "before" | "after";
type ActiveDrop = {id:string; placement:DropPlacement};
type NodeDrag = {items: Item[]; ids: Set<string>; kind: Item["kind"] | null};
type Menu = {id:string; x:number; y:number; origin:HTMLButtonElement};

export function ResearchTree({workspaceId,tree,selected,onSelect,onCreate,onCreateUnclassified,onImportUnclassified,archived,onArchiveToggle,onMove,onRename,onManage,onImport,onExport}: {
  workspaceId:string;tree:TreeEntry[];selected:string|null;onSelect:(item:Item)=>Promise<boolean>;onCreate:()=>void;
  onCreateUnclassified:()=>void;onImportUnclassified:()=>void;
  archived:boolean;onArchiveToggle:()=>void;onMove:(items:Item[],destination?:TreeDestination)=>void;
  onRename:(item:Item)=>void;onManage:(item:Item)=>void;
  onImport:(item:Item)=>void;onExport:(items:Item[])=>void;
}) {
  const key=`researchatlas.tree.expanded.${workspaceId}`;
  const [expanded,setExpanded] = useState<Set<string>>(()=>{
    const saved=loadPreference(key);
    return new Set(Array.isArray(saved)?saved.filter((id):id is string=>typeof id==="string"):[]);
  });
  const [query,setQuery]=useState("");
  const [searchPage,setSearchPage]=useState(0);
  const [selecting,setSelecting]=useState(false);
  const [checked,setChecked]=useState(new Set<string>());
  const [focused,setFocused]=useState<string|null>(null);
  const [draggedId,setDraggedId]=useState<string|null>(null);
  const [drop,setDrop]=useState<ActiveDrop|null>(null);
  const [menu,setMenu]=useState<Menu|null>(null);
  const [showEmptyUnclassified,setShowEmptyUnclassified]=useState(false);
  const drag=useRef<NodeDrag | null>(null);
  const menuRef=useRef<HTMLDivElement>(null);
  const listRef=useRef<HTMLDivElement>(null);
  const virtualListRef=useRef<HTMLDivElement>(null);
  const rowRefs=useRef(new Map<string,HTMLDivElement>());
  const scrollToSelected=useRef<string|null>(null);
  const focusAfterSearch=useRef<string|null>(null);
  const pendingFocus=useRef<string|null>(null);
  const [rowWindow,setRowWindow]=useState({first:0,last:36,height:33});
  const children=useMemo(()=>byParent(tree),[tree]);
  const unclassified=children.get(null)?.find(isUnclassifiedRoot);
  const unclassifiedId=unclassified?.id??UNCLASSIFIED_PARENT;
  const known=useMemo(()=>new Map(tree.map(({record})=>[record.id,record])),[tree]);
  const selectedKnown=selected!==null && known.has(selected);
  const selectedPath=selected ? ancestorIds(selected,known).join(",") : "";
  const checkedRows=useMemo(()=>tree.flatMap(({record})=>checked.has(record.id)?[record]:[]),[checked,tree]);
  const normalized=searchText(query);
  const filtering=Boolean(normalized);
  const showUnclassifiedAction=unclassified ? expanded.has(unclassified.id)&&!filtering : showEmptyUnclassified;
  const searchPaths=useMemo(()=>{
    const paths=filtering ? treePathLabels(tree) : new Map<string,string>();
    for(const [id,path] of paths) paths.set(id,searchText(path));
    return paths;
  },[filtering,tree]);
  const searchMatches=useMemo(()=>normalized ? tree.filter(({record})=>record.id!==unclassified?.id &&
    searchPaths.get(record.id)?.includes(normalized)) : [],
    [tree,normalized,unclassified,searchPaths]);
  const searchPages=Math.max(1,Math.ceil(searchMatches.length/searchPageSize));
  const searchIndex=Math.min(searchPage,searchPages-1);
  useEffect(()=>{storePreference(key,[...expanded]);},[key,expanded]);
  useLayoutEffect(()=>{
    if (!selectedKnown || !selected) return;
    scrollToSelected.current=selected;
    setFocused(selected);
    setQuery("");
    setSearchPage(0);
    if (selectedPath) {
      const ancestors=selectedPath.split(",");
      setExpanded(previous=>ancestors.every(id=>previous.has(id)) ? previous : new Set([...previous,...ancestors]));
    }
  },[selected,selectedKnown,selectedPath]);
  useLayoutEffect(()=>{
    const element=menuRef.current;
    if(!menu||!element)return;
    element.style.left=`${Math.max(8,Math.min(menu.x,window.innerWidth-element.offsetWidth-8))}px`;
    element.style.top=`${Math.max(8,Math.min(menu.y,window.innerHeight-element.offsetHeight-8))}px`;
  },[menu]);
  useEffect(()=>{
    if(!menu)return;
    menuRef.current?.querySelector("button")?.focus();
    const outside=(event:globalThis.PointerEvent)=>{
      if(!menuRef.current?.contains(event.target as Node))setMenu(null);
    };
    const escape=(event:globalThis.KeyboardEvent)=>{
      if(event.key==="Escape"){event.preventDefault();setMenu(null);menu.origin.focus();}
    };
    document.addEventListener("pointerdown",outside);
    document.addEventListener("keydown",escape);
    return()=>{document.removeEventListener("pointerdown",outside);document.removeEventListener("keydown",escape);};
  },[menu]);

  const visible=useMemo(()=>{
    if(filtering) {
      return searchMatches.slice(searchIndex*searchPageSize,(searchIndex+1)*searchPageSize);
    }
    const entries:TreeEntry[]=[];
    const pending=(children.get(null)??[]).filter(record=>record!==unclassified).reverse().map(record=>({record,depth:0}));
    if(unclassified) pending.push({record:unclassified,depth:0});
    while(pending.length){
      const next=pending.pop();
      if(!next) break;
      if(next.record!==unclassified)entries.push(next);
      if(expanded.has(next.record.id)) {
        for(const record of [...(children.get(next.record.id)??[])].reverse()) {
          pending.push({record,depth:next.depth+1});
        }
      }
    }
    return entries;
  },[children,expanded,filtering,searchMatches,searchIndex,unclassified]);
  const rowIndex=useMemo(()=>new Map(visible.map(({record},index)=>[record.id,index])),[visible]);
  const tabStop=focused && (focused===unclassifiedId||rowIndex.has(focused)) ? focused
    : selected && (selected===unclassifiedId||rowIndex.has(selected)) ? selected : unclassifiedId;
  const updateRowWindow=useCallback(()=>{
    const viewport=listRef.current;
    const rows=virtualListRef.current;
    if(!viewport||!rows)return;
    const height=Number.parseFloat(getComputedStyle(rows).getPropertyValue("--tree-row-height"))||33;
    const top=viewport.scrollTop-rows.offsetTop;
    const first=Math.max(0,Math.floor(top/height)-treeOverscan);
    const last=Math.max(first,Math.ceil((top+viewport.clientHeight)/height)+treeOverscan);
    setRowWindow(current=>current.first===first&&current.last===last&&current.height===height?current:{first,last,height});
  },[]);
  useLayoutEffect(()=>{
    const viewport=listRef.current;
    if(!viewport||!virtualListRef.current)return;
    updateRowWindow();
    const resize=new ResizeObserver(updateRowWindow);
    resize.observe(viewport);
    const pinned=viewport.querySelector(".tree-unclassified");
    if(pinned)resize.observe(pinned);
    const action=viewport.querySelector(".tree-unclassified-action");
    if(action)resize.observe(action);
    return()=>resize.disconnect();
  },[filtering,unclassifiedId,showUnclassifiedAction,visible.length,updateRowWindow]);
  useLayoutEffect(()=>{
    if(normalized||!scrollToSelected.current)return;
    const viewport=listRef.current;
    const row=rowRefs.current.get(scrollToSelected.current);
    if(!viewport||!row)return;
    revealTreeRow(viewport,row);
    if(focusAfterSearch.current===scrollToSelected.current) {
      row.querySelector<HTMLButtonElement>(".tree-node")?.focus({preventScroll:true});
      focusAfterSearch.current=null;
    }
    scrollToSelected.current=null;
    updateRowWindow();
  },[normalized,selected,selectedPath,visible,focused,updateRowWindow]);
  useLayoutEffect(()=>{
    const id=pendingFocus.current;
    const viewport=listRef.current;
    const row=id?rowRefs.current.get(id):undefined;
    if(!viewport||!row)return;
    pendingFocus.current=null;
    row.querySelector<HTMLButtonElement>(".tree-node")?.focus({preventScroll:true});
    revealTreeRow(viewport,row);
    updateRowWindow();
  },[focused,updateRowWindow]);

  function toggleChecked(id:string) {
    setChecked(previous=>{
      const next=new Set(previous);
      if(next.has(id))next.delete(id);else next.add(id);
      return next;
    });
  }

  async function select(record:Item, modifier:boolean, keyboard:boolean) {
    if(selecting||modifier){setSelecting(true);toggleChecked(record.id);return;}
    if(!await onSelect(record)) return;
    if(normalized) {
      scrollToSelected.current=record.id;
      focusAfterSearch.current=keyboard?record.id:null;
      setExpanded(previous=>new Set([...previous,...ancestorIds(record.id,known)]));
      setQuery(current=>current===query ? "" : current);
    }
  }

  function openMenu(record:Item|string, origin:HTMLButtonElement, x:number, y:number) {
    setMenu({id:typeof record === "string" ? record : record.id,origin,x,y});
  }

  function toggleExpanded(id:string) {
    setExpanded(previous=>{
      const next=new Set(previous);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  }

  function focusNode(id:string|undefined|null) {
    if(!id)return;
    const row=rowRefs.current.get(id);
    const viewport=listRef.current;
    if(!viewport)return;
    if(!row){
      pendingFocus.current=id;
      setFocused(id);
      return;
    }
    row.querySelector<HTMLButtonElement>(".tree-node")?.focus({preventScroll:true});
    revealTreeRow(viewport,row);
  }

  function keyed(event:KeyboardEvent<HTMLButtonElement>, record?:Item) {
    const id=record?.id??UNCLASSIFIED_PARENT;
    if(event.key==="F2"&&record){
      event.preventDefault();onRename(record);
    } else if(event.key==="ContextMenu"||(event.shiftKey&&event.key==="F10")){
      event.preventDefault();
      const rect=event.currentTarget.getBoundingClientRect();
      openMenu(id,event.currentTarget,rect.left,rect.bottom);
    } else if (["ArrowUp","ArrowDown","Home","End"].includes(event.key)) {
      event.preventDefault();
      const index=rowIndex.get(id)??-1;
      const adjacent=index+(event.key==="ArrowDown"?1:-1);
      const next=event.key==="Home" ? unclassifiedId : event.key==="End" ? visible.at(-1)?.record.id??unclassifiedId
        : adjacent===-1 ? unclassifiedId : visible[adjacent]?.record.id;
      focusNode(next);
    } else if (!filtering && (event.key==="ArrowLeft" || event.key==="ArrowRight")) {
      event.preventDefault();
      if (!record) {
        setShowEmptyUnclassified(event.key==="ArrowRight");
      } else if (event.key==="ArrowLeft") {
        if (expanded.has(id)) toggleExpanded(id); else focusNode(record.scope_id);
      } else {
        const firstChild=children.get(id)?.[0];
        if (expanded.has(id)) focusNode(firstChild?.id);
        else if (firstChild||record===unclassified) toggleExpanded(id);
      }
    }
  }

  function position(event:DragEvent<HTMLDivElement>, target:Item):ActiveDrop|null {
    const moving=drag.current;
    if(!moving?.kind || !event.dataTransfer.types.includes(treeMime) || normalized) return null;
    const {ids, kind}=moving;
    if(ids.has(target.id) || ancestorIds(target.id,known).some(id=>ids.has(id)))return null;
    if(target===unclassified)return {id:target.id,placement:"inside"};
    const {top,height}=event.currentTarget.getBoundingClientRect();
    const ratio=(event.clientY-top)/height;
    const inside=target.kind==="category" && target.fields.role===(kind==="topic"?"direction":"branch");
    if(inside&&ratio>=0.25&&ratio<=0.75)return {id:target.id,placement:"inside"};
    if(target.kind!==kind)return null;
    return {id:target.id,placement:ratio<0.5?"before":"after"};
  }

  function acceptsUnclassified(event:DragEvent<HTMLDivElement>) {
    return Boolean(drag.current?.kind && event.dataTransfer.types.includes(treeMime) && !normalized);
  }

  function endDrag() {
    drag.current=null;
    setDraggedId(null);
    setDrop(null);
  }

  const menuItem = menu && known.get(menu.id);
  return <aside className="tree-panel" aria-label="科研分类">
    <header className="tree-heading"><h2>科研分类</h2><div className="tree-heading-actions">
      <Button variant="ghost" aria-pressed={selecting} onClick={()=>{setSelecting(!selecting);if(selecting)setChecked(new Set());}}>多选</Button>
      <Button icon={Plus} variant="ghost" onClick={onCreate} aria-label="新建分类"/>
    </div></header>
    <input className="tree-search" placeholder="筛选节点或路径" aria-label="筛选分类树" value={query} onChange={event=>{
      setQuery(event.target.value);setSearchPage(0);
    }}/>
    <label className="tree-filter"><input type="checkbox" checked={archived} onChange={onArchiveToggle}/>显示已归档</label>
    {normalized&&<div className="tree-search-results">
      <span role="status">匹配 {searchMatches.length + (searchText(unclassified?label(unclassified):"未分类").includes(normalized)?1:0)} 个节点</span>
      <Pagination page={searchIndex} pages={searchPages} label="分类树筛选结果分页" onChange={page=>{
        setSearchPage(page);listRef.current?.scrollTo({top:0});
      }}/>
    </div>}
    {selecting&&<div className="tree-selection">
      <span>已选 {checkedRows.length} 项</span>
      <Button onClick={()=>onMove(checkedRows)} disabled={!checkedRows.length}>批量移动</Button>
    </div>}
    <div className="tree-list" ref={listRef} onScroll={updateRowWindow}>
      {!unclassified&&<div className="tree-row tree-unclassified" style={{paddingInlineStart:4}} ref={element=>{
        if(element)rowRefs.current.set(UNCLASSIFIED_PARENT,element);else rowRefs.current.delete(UNCLASSIFIED_PARENT);
      }}
        data-drop={drop?.id===UNCLASSIFIED_PARENT?"inside":undefined}
        onDragOver={event=>{
          if(!acceptsUnclassified(event))return;
          event.preventDefault();event.dataTransfer.dropEffect="move";
          setDrop(previous=>previous?.id===UNCLASSIFIED_PARENT?previous:{id:UNCLASSIFIED_PARENT,placement:"inside"});
        }}
        onDragLeave={event=>{
          const next=event.relatedTarget;
          if(!(next instanceof Node)||!event.currentTarget.contains(next))setDrop(null);
        }}
        onDrop={event=>{
          const allowed=acceptsUnclassified(event);
          const source=drag.current?.items;
          endDrag();
          if(!allowed||!source)return;
          event.preventDefault();onMove(source,{parent_id:UNCLASSIFIED_PARENT});
        }}>
        <button type="button" className="tree-node tree-empty-unclassified" aria-expanded={showEmptyUnclassified}
          tabIndex={tabStop===UNCLASSIFIED_PARENT?0:-1} onFocus={()=>setFocused(UNCLASSIFIED_PARENT)}
          onClick={()=>setShowEmptyUnclassified(open=>!open)}
          onContextMenu={event=>{event.preventDefault();openMenu(UNCLASSIFIED_PARENT,event.currentTarget,event.clientX,event.clientY);}}
          onKeyDown={event=>keyed(event)}>
          {showEmptyUnclassified?<ChevronDown size={14}/>:<ChevronRight size={14}/>}<Inbox size={16}/><span>未分类</span>
        </button>
      </div>}
      {unclassified&&renderRow({record:unclassified,depth:0})}
      {showUnclassifiedAction&&<div className="tree-unclassified-action">
        <Button variant="ghost" icon={Plus} onClick={onCreateUnclassified}>新建待归类选题</Button>
      </div>}
      {filtering ? visible.map(entry=>renderRow(entry))
        : <div className="tree-scroll-rows" ref={virtualListRef} style={{height:visible.length*rowWindow.height}}>
          {renderedRows().map(index=>{
            const entry=visible[index];
            return entry&&renderRow(entry,index);
          })}
        </div>}
      {!visible.length&&<div className="tree-empty">
        {normalized?"没有其他匹配节点":"暂无其他分类"}
      </div>}
    </div>
    {menu&&(menuItem||menu.id===UNCLASSIFIED_PARENT&&!unclassified)&&<div className="tree-context" ref={menuRef}
      role="group" aria-label={`${menuItem?label(menuItem):"未分类"} 操作`}>
      {menuItem ? <>
      <Button variant="ghost" onClick={()=>{setMenu(null);onRename(menuItem);}}>重命名</Button>
      <Button variant="ghost" onClick={()=>{setMenu(null);onMove(checked.has(menuItem.id)?checkedRows:[menuItem]);}}>移动</Button>
      <Button variant="ghost" onClick={()=>{setMenu(null);onManage(menuItem);}}>管理节点</Button>
      <Button variant="ghost" onClick={()=>{setMenu(null);onImport(menuItem);}}>导入</Button>
      <Button variant="ghost" onClick={()=>{setMenu(null);onExport(checked.has(menuItem.id)?checkedRows:[menuItem]);}}>导出</Button>
      </> : <Button variant="ghost" onClick={()=>{setMenu(null);onImportUnclassified();}}>导入</Button>}
    </div>}
  </aside>;

  function renderedRows() {
    const indices=new Set<number>();
    const end=Math.min(rowWindow.last,visible.length);
    for(let index=rowWindow.first;index<end;index++)indices.add(index);
    // Preserve the tab stop, drop source and menu trigger when they scroll off screen.
    for(const id of [tabStop,draggedId,menu?.id]) {
      const index=id?rowIndex.get(id):undefined;
      if(index!==undefined)indices.add(index);
    }
    return [...indices].sort((left,right)=>left-right);
  }

  function renderRow({record,depth}:TreeEntry,index?:number) {
    const open=expanded.has(record.id);
    const count=children.get(record.id)?.length??0;
    const pinned=record===unclassified;
    const Icon=pinned?Inbox:treeIcon(record);
    const path=normalized ? ancestorIds(record.id,known).reverse().flatMap(id=>{
      const item=known.get(id);return item?[label(item)]:[];
    }) : [];
    return <div key={record.id} ref={element=>{
      if(element)rowRefs.current.set(record.id,element);else rowRefs.current.delete(record.id);
    }} className={`tree-row${pinned?" tree-unclassified":""}${selected===record.id?" active":""}`}
      style={{paddingInlineStart:normalized?4:Math.min(depth,10)*14+4,
        top:index===undefined?undefined:index*rowWindow.height}}
      data-drop={drop?.id===record.id?drop.placement:undefined}
      onDragOver={event=>{
        const next=position(event,record);
        if(next){event.preventDefault();event.dataTransfer.dropEffect="move";}
        setDrop(previous=>previous?.id===next?.id&&previous?.placement===next?.placement?previous:next);
      }}
      onDragLeave={event=>{
        const next=event.relatedTarget;
        if(!(next instanceof Node)||!event.currentTarget.contains(next))setDrop(null);
      }}
      onDrop={event=>{
        const target=position(event,record);
        const source=drag.current?.items;
        endDrag();
        if(!target||!source)return;
        event.preventDefault();
        onMove(source,target.placement==="inside"?{parent_id:target.id===unclassified?.id?UNCLASSIFIED_PARENT:target.id}
          :{parent_id:record.scope_id,anchor:{id:target.id,side:target.placement}});
      }}>
      {(count>0||pinned)&&!normalized ? <button type="button" className="tree-toggle" aria-label={open?"折叠下级":"展开下级"}
        tabIndex={-1} aria-expanded={open} onClick={()=>toggleExpanded(record.id)}>{open?<ChevronDown size={14}/>:<ChevronRight size={14}/>}</button>:<span className="tree-toggle"/>}
      {selecting&&<input className="tree-check" type="checkbox" tabIndex={-1} aria-label={`选择 ${label(record)}`}
        checked={checked.has(record.id)} onChange={()=>toggleChecked(record.id)}/>}
      <button type="button" className="tree-node" title={label(record)} aria-label={label(record)}
        tabIndex={tabStop===record.id?0:-1} onFocus={()=>setFocused(record.id)}
        aria-current={selected===record.id?"true":undefined}
        aria-expanded={!filtering&&(count>0||pinned)?open:undefined}
        aria-pressed={selecting?checked.has(record.id):undefined}
        onClick={event=>void select(record,event.ctrlKey||event.metaKey,event.detail===0)} onKeyDown={event=>keyed(event,record)}
        onContextMenu={event=>{event.preventDefault();openMenu(record,event.currentTarget,event.clientX,event.clientY);}}
        draggable={!normalized} onDragStart={event=>{
          const items=checked.has(record.id)?checkedRows:[record];
          const roots=moveRoots(items,known);
          const kind=roots[0]?.kind;
          drag.current={items,ids:new Set(items.map(item=>item.id)),kind:kind&&roots.every(item=>item.kind===kind)?kind:null};
          setDraggedId(record.id);
          event.dataTransfer.setData(treeMime,record.id);event.dataTransfer.effectAllowed="move";
        }} onDragEnd={endDrag}>
        <Icon size={16} className={record.kind==="topic"?"topic-icon":""}/>
        <span className="tree-node-text"><span>{label(record)}</span>
          {!!path.length&&<small>{path.join(" / ")}</small>}</span>
      </button>
    </div>;
  }
}
