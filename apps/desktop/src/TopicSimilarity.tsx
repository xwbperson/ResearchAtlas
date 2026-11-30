import { useEffect, useState } from "react";
import { errorText, request, type Item } from "./api";

interface SimilarTopic {
  record: Item;
  path: string[];
  archived: boolean;
  match: "exact" | "similar";
}
interface SimilarTopicsResult {items: SimilarTopic[]; total: number}
interface Check {
  key: string;
  status: "loading" | "ready" | "error";
  result?: SimilarTopicsResult;
  failure?: string;
}

export function useSimilarTopics(token: string, title: string, enabled: boolean, excludeId?: string) {
  const name = title.trim();
  const key = enabled && name ? JSON.stringify([token, name, excludeId ?? null]) : "";
  const [check, setCheck] = useState<Check>({key: "", status: "ready"});
  useEffect(() => {
    if (!key) return;
    let active = true;
    setCheck({key, status: "loading"});
    const timer = window.setTimeout(() => {
      void request<SimilarTopicsResult>(token, "topic similar", {title: name, exclude_id: excludeId ?? null})
        .then(result => { if (active) setCheck({key, status: "ready", result}); })
        .catch(error => { if (active) setCheck({key, status: "error", failure: errorText(error)}); });
    }, 300);
    return () => {active = false; window.clearTimeout(timer);};
  }, [key, token, name, excludeId]);
  const current = key && check.key === key ? check : null;
  return {
    pending: Boolean(key && (!current || current.status === "loading")),
    result: current?.status === "ready" ? current.result : undefined,
    failure: current?.status === "error" ? current.failure : undefined,
  };
}

export function SimilarTopicNotice({check, directionId}: {
  check: ReturnType<typeof useSimilarTopics>; directionId?: string | null;
}) {
  if (check.pending) return <p className="muted" role="status">正在查找相似选题</p>;
  if (check.failure) return <p className="quiet-note" role="status">无法检查相似选题：{check.failure}。仍可继续保存。</p>;
  const result = check.result;
  if (!result?.total) return null;
  return <div className="inline-alert" role="status">
    <p>发现 {result.total} 个名称相同或相近的选题，仅供参考，不会自动合并。</p>
    <ul>{result.items.map(item => <li key={item.record.id}>
      {item.path.join(" › ")} · {item.match === "exact" ? "名称相同" : "名称相近"}
      {directionId && item.record.scope_id === directionId ? " · 同一方向" : ""}{item.archived ? " · 已归档" : ""}
    </li>)}</ul>
    {result.total > result.items.length && <p>仅显示前 {result.items.length} 项。</p>}
  </div>;
}
