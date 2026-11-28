import { words, type Item, type ResearchGraph, type TreeEntry } from "./api";
import { MAP_NODE_HEIGHT, MAP_NODE_WIDTH, mapNodeTitle, type Layout, type MapDirection, type MapView } from "./mapImage";

export function topicTotals(tree:TreeEntry[]) {
  const index=new Map(tree.map(({record})=>[record.id,record]));
  const totals=new Map<string,number>();
  for(const {record} of tree){
    if(record.kind!=="topic")continue;
    const seen=new Set<string>();
    let parent=record.scope_id;
    while(parent&&!seen.has(parent)){
      seen.add(parent);totals.set(parent,(totals.get(parent)??0)+1);
      parent=index.get(parent)?.scope_id??null;
    }
  }
  return totals;
}

export function projectKeywords(graph:ResearchGraph,limit:number):MapView {
  const byTerm=new Map<string,{title:string;records:Map<string,number>}>();
  for(const {record,depth} of graph.nodes){
    for(const title of words(record,"keywords")){
      const term=title.trim().normalize("NFKC").toLocaleLowerCase();
      if(!term)continue;
      const group=byTerm.get(term)??{title,records:new Map()};
      group.records.set(record.id,depth);
      byTerm.set(term,group);
    }
  }
  const shared=[...byTerm].filter(([,group])=>group.records.size>1)
    .sort(([left,a],[right,b])=>b.records.size-a.records.size||left.localeCompare(right,"zh-CN"));
  const count=Math.max(0,limit-graph.nodes.length);
  const displayed=shared.slice(0,count);
  const nodes:MapView["nodes"]=[...graph.nodes],edges=[...graph.edges];
  for(const [term,{title,records}] of displayed){
    const keyword={id:"keyword:"+term,kind:"keyword" as const,title};
    nodes.push({record:keyword,depth:1+Math.min(...records.values())});
    for(const id of records.keys()){
      edges.push({id:JSON.stringify([keyword.id,id]),from:id,to:keyword.id,kind:"keyword",
        note:"两个或多个可见节点登记了同一关键词。"});
    }
  }
  return {nodes,edges,hidden:graph.hidden+shared.length-displayed.length};
}

export function layoutScene(view:MapView,direction:MapDirection,moved:ReadonlyMap<string,{x:number;y:number}>):Layout {
  const counts=new Map<number,number>();
  const positions=new Map<string,{x:number;y:number}>();
  let width=0,height=0;
  const nodes=[...view.nodes].sort((left,right)=>left.depth-right.depth||
    mapNodeTitle(left.record).localeCompare(mapNodeTitle(right.record),"zh-CN")||left.record.id.localeCompare(right.record.id));
  for(const {record,depth} of nodes){
    const index=counts.get(depth)??0;
    counts.set(depth,index+1);
    const {x,y}=moved.get(record.id)??{
      x:24+(direction==="horizontal"?depth*252:index*218),
      y:20+(direction==="horizontal"?index*62:depth*106),
    };
    positions.set(record.id,{x,y});
    width=Math.max(width,x+MAP_NODE_WIDTH+28);height=Math.max(height,y+MAP_NODE_HEIGHT+32);
  }
  return {width,height,positions,direction};
}

export function locateTreeNode(record:Item,tree:TreeEntry[],groups:Map<string|null,TreeEntry[]>,limit:number){
  const index=new Map(tree.map(({record})=>[record.id,record]));
  const ancestors=new Set<string>();
  let parent=record.scope_id;
  while(parent&&!ancestors.has(parent)){
    ancestors.add(parent);parent=index.get(parent)?.scope_id??null;
  }
  const localRoot=record.scope_id;
  const siblings=groups.get(localRoot)??[];
  const indexAmongSiblings=siblings.findIndex(({record:item})=>item.id===record.id);
  const root=indexAmongSiblings>=limit-1?record.id:localRoot??record.id;
  return {root,expanded:Object.fromEntries([...ancestors].map(id=>[id,true]))};
}
