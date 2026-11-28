import { decisionStatus, field, label, researchStatus, words, type TreeEntry } from "./api";
import type { EvaluationOverview } from "./Evaluation";

export interface EvaluationFilters {
  scope: "direction" | "topic";
  query: string;
  rating: string;
  category: string;
  status: string;
  decision: string;
  attention: string;
  verification: string;
  template: string;
  minimum: string;
  maximum: string;
  updatedAfter: string;
  includeArchived: boolean;
  order: string;
}

const statusOrder = Object.keys(researchStatus);
const decisionOrder = Object.keys(decisionStatus);

export function filterEvaluations(tree: TreeEntry[], overview: EvaluationOverview[], filters: EvaluationFilters, scopeIds: readonly string[] = []) {
  const evaluations = new Map(overview.map(row => [row.id, row]));
  const byId = new Map(tree.map(({record}) => [record.id, record]));
  const included = new Set(scopeIds);
  const query = filters.query.trim().normalize("NFKC").toLocaleLowerCase();
  const after = filters.updatedAfter ? new Date(`${filters.updatedAfter}T00:00:00`).getTime() : 0;
  const matching = tree.flatMap(({record}) => {
    if (record.deleted_at || (filters.scope === "topic" ? record.kind !== "topic" : record.fields.role !== "direction")) return [];
    if (included.size && !included.has(record.id)) return [];
    if (filters.status && field(record, "research_status") !== filters.status) return [];
    if (filters.decision && filters.scope === "topic" && field(record, "decision_status") !== filters.decision) return [];
    if (filters.attention && field(record, "attention") !== filters.attention) return [];
    if (after && new Date(record.updated_at).getTime() < after) return [];
    if (query && ![label(record),field(record,"title_en"),...words(record,"keywords"),...words(record,"tags")]
      .some(word=>word.normalize("NFKC").toLocaleLowerCase().includes(query))) return [];
    let inCategory = !filters.category;
    const path = [];
    const seen = new Set<string>();
    for (let node: typeof record | undefined = record; node && !seen.has(node.id); node = node.scope_id ? byId.get(node.scope_id) : undefined) {
      if (!filters.includeArchived && node.archived_at) return [];
      seen.add(node.id);
      inCategory ||= node.id === filters.category;
      if (node.id !== record.id) path.unshift(label(node));
    }
    if (!inCategory) return [];
    const evaluation = evaluations.get(record.id);
    if (filters.rating === "scored" && !evaluation) return [];
    if (filters.rating === "empty" && evaluation) return [];
    if (filters.rating === "complete" && evaluation?.summary.score == null) return [];
    if (filters.rating === "partial" && (!evaluation || evaluation.summary.score !== null)) return [];
    if (filters.verification && evaluation?.verification_status !== filters.verification) return [];
    return [{record, evaluation, path}];
  });
  const templates = new Map(overview.map(row => [row.template_key, `${row.template_title} v${row.template_version}`]));
  const narrowed = filters.template ? matching.filter(row => row.evaluation?.template_key === filters.template) : matching;
  const comparable = new Set(narrowed.flatMap(({evaluation}) => evaluation ? [evaluation.template_key] : [])).size <= 1;
  const hasScoreRange = filters.minimum !== "" || filters.maximum !== "";
  const minimum = filters.minimum === "" ? 0 : Number(filters.minimum);
  const maximum = filters.maximum === "" ? 10 : Number(filters.maximum);
  const invalidRange = comparable && hasScoreRange && (!Number.isFinite(minimum) || !Number.isFinite(maximum) || minimum < 0 || maximum > 10 || minimum > maximum);
  const rows = (invalidRange ? [] : narrowed.filter(({evaluation}) => {
    if (!comparable || !hasScoreRange) return true;
    const score = evaluation?.summary.score;
    return score != null && score >= minimum - 1e-9 && score <= maximum + 1e-9;
  })).sort((left, right) => {
    if (filters.order === "manual") return 0;
    const score = (row: typeof left) => row.evaluation?.summary.score ?? -1;
    const order = filters.order === "score" && comparable ? score(right) - score(left)
      : filters.order === "updated" ? right.record.updated_at.localeCompare(left.record.updated_at)
      : filters.order === "status" ? statusOrder.indexOf(field(left.record, "research_status")) - statusOrder.indexOf(field(right.record, "research_status"))
      : filters.order === "decision" ? decisionOrder.indexOf(field(left.record, "decision_status")) - decisionOrder.indexOf(field(right.record, "decision_status"))
      : 0;
    return order || label(left.record).localeCompare(label(right.record), "zh-CN");
  });
  return { rows, templates, comparable, invalidRange };
}
