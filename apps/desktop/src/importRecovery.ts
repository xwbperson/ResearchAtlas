import { createContext } from "react";

export type PendingImport = {
  operation: string;
  plan: string;
  options: Record<string, unknown>;
  name: string;
  directory: boolean;
};

export const ImportRecoveryContext = createContext<string|null>(null);

export function importRecoveryKey(workspaceId: string, path: string) {
  return `researchatlas.import.pending.${JSON.stringify([workspaceId, path])}`;
}

function decodePendingImport(stored: string|null): PendingImport|null {
  const row = JSON.parse(stored ?? "null") as Partial<PendingImport>|null;
  if (!row || typeof row.operation !== "string" || typeof row.plan !== "string" || typeof row.name !== "string" ||
      typeof row.directory !== "boolean" || !row.options || typeof row.options !== "object" || Array.isArray(row.options) ||
      typeof row.options.expected_package_fingerprint !== "string") return null;
  return row as PendingImport;
}

export function readPendingImport(key: string|null, operation?: string): PendingImport|null {
  if (!key) return null;
  try {
    if (operation) return decodePendingImport(localStorage.getItem(`${key}.${operation}`));
    for (let index = 0; index < localStorage.length; index++) {
      const candidate = localStorage.key(index);
      if (!candidate?.startsWith(`${key}.`)) continue;
      const pending = decodePendingImport(localStorage.getItem(candidate));
      if (pending && candidate === `${key}.${pending.operation}`) return pending;
    }
    return null;
  } catch { return null; }
}

export function savePendingImport(key: string|null, pending: PendingImport) {
  if (!key) return;
  try {
    localStorage.setItem(`${key}.${pending.operation}`, JSON.stringify(pending));
  } catch { /* The import dialog retains the pending operation in this session. */ }
}

export function clearPendingImport(key: string|null, operation: string) {
  if (!key) return;
  try { localStorage.removeItem(`${key}.${operation}`); } catch { /* Leave the original identifier if storage is unavailable. */ }
}
