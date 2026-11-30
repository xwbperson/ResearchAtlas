import { useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { beginExchangeJob, cancelExchangeJob, endExchangeJob, errorText } from "./api";
import { Button } from "./components";

interface BackupProgressEvent {
  token: string | null;
  job: string;
  stage: string;
  processed: number;
  total: number;
  cancellable: boolean;
}

export function useBackupProgress(token: string | null, kind: "backup" | "restore") {
  const active = useRef<string | null>(null);
  const [event, setEvent] = useState<BackupProgressEvent | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [failure, setFailure] = useState("");

  async function run<T>(work: (job: string) => Promise<T>): Promise<T | undefined> {
    if (active.current) return;
    const job = crypto.randomUUID();
    active.current = job;
    let registered = false;
    let stop: (() => void) | undefined;
    try {
      stop = await listen<BackupProgressEvent>("researchatlas-backup-progress", ({payload}) => {
        if (active.current === job && payload.job === job && payload.token === token) setEvent(payload);
      });
      await beginExchangeJob(token, job, kind);
      registered = true;
      return await work(job);
    } finally {
      active.current = null;
      stop?.();
      setEvent(null); setCancelling(false); setFailure("");
      if (registered) await endExchangeJob(token, job).catch(() => {});
    }
  }

  async function cancel() {
    const job = active.current;
    if (!job || !event?.cancellable || cancelling) return;
    setCancelling(true); setFailure("");
    try {
      const accepted = await cancelExchangeJob(token, job);
      if (active.current === job && !accepted) setCancelling(false);
    } catch (error) {
      if (active.current === job) {setFailure(errorText(error)); setCancelling(false);}
    }
  }

  return {run, event, cancelling, failure, cancel};
}

const STAGES: Record<string, [string, string?]> = {
  synchronizing: ["正在同步外部正文", "份"],
  database: ["正在检查数据库"],
  scan_files: ["正在核对工作区文件", "项"],
  scan_records: ["正在检查记录、关系和任务", "条"],
  snapshot: ["正在复制数据库快照", "页"],
  gathering: ["正在整理备份文件清单", "项"],
  zip_entries: ["正在检查 ZIP 条目", "项"],
  manifest: ["正在核对备份清单", "项"],
  checking_files: ["正在校验解压文件的散列", "份"],
  drafts: ["正在检查已落盘草稿"],
  finalizing: ["正在整理备份归档"],
  publishing: ["正在发布结果"],
};

export function BackupProgress({operation, fallback}: {
  operation: ReturnType<typeof useBackupProgress>; fallback: string;
}) {
  const {event, cancelling, failure, cancel} = operation;
  let status = fallback;
  if (event) {
    const {stage, processed, total} = event;
    if (stage === "writing" || stage === "unpacking") {
      const mib = (bytes: number) => (bytes / 1024 ** 2).toLocaleString(undefined, {maximumFractionDigits: 2});
      status = `${stage === "writing" ? "正在写入备份" : "正在解压备份"} · ${mib(processed)} / ${mib(total)} MiB`;
    } else {
      const [label, unit] = STAGES[stage] ?? [fallback];
      status = unit && (processed > 0 || total > 0)
        ? `${label} · ${processed.toLocaleString()}${total ? ` / ${total.toLocaleString()}` : ""} ${unit}`
        : label;
    }
  }
  return <div className="quiet-note exchange-progress">
    <p role="status">{status}</p>
    {event && event.total > 0 && <progress aria-label="当前步骤进度" value={event.processed} max={event.total}/>}
    {event?.cancellable && <div><Button disabled={cancelling} onClick={() => void cancel()}>
      {cancelling ? "正在取消" : "取消操作"}
    </Button></div>}
    {cancelling && event?.cancellable && <p className="muted" role="status">等待当前步骤结束。</p>}
    {failure && <p role="alert" className="form-error">{failure}</p>}
  </div>;
}
