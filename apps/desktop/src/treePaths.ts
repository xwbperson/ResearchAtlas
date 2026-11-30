import { label, type Item, type TreeEntry } from "./api";

/** Build complete paths even when callers provide only a subset of the tree. */
export function treePathLabels(tree: readonly TreeEntry[]): Map<string, string> {
  const byId = new Map(tree.map(({record}) => [record.id, record]));
  const paths = new Map<string, string>();
  for (const {record} of tree) {
    const chain: Item[] = [];
    const seen = new Set<string>();
    let current: Item | undefined = record;
    while (current && !paths.has(current.id) && !seen.has(current.id)) {
      seen.add(current.id);
      chain.push(current);
      current = current.scope_id ? byId.get(current.scope_id) : undefined;
    }
    let prefix = current ? paths.get(current.id) ?? "" : "";
    for (const item of chain.reverse()) {
      prefix = prefix ? `${prefix} / ${label(item)}` : label(item);
      paths.set(item.id, prefix);
    }
  }
  return paths;
}

export function treeLocationChoices(tree: readonly TreeEntry[], paths: ReadonlyMap<string, string>) {
  return tree.map(({record}) => ({id: record.id, title: paths.get(record.id) ?? label(record)}));
}
