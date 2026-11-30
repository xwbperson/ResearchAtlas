interface EditorRegistration {
  container: () => HTMLElement | null;
  save: () => void;
  check: () => Promise<boolean>;
}

export const EDITOR_STATUS = {
  conflict: {text: "正文有冲突", tone: "warning"},
  memory: {text: "草稿仅在内存", tone: "warning"},
  failed: {text: "正文操作失败", tone: "warning"},
  unavailable: {text: "正文不可读取", tone: "warning"},
  syncPending: {text: "磁盘正文待同步", tone: "pending"},
  saving: {text: "正在保存正文", tone: "pending"},
  discarding: {text: "正在放弃草稿", tone: "pending"},
  dirty: {text: "正文有未保存的改动", tone: "pending"},
  draft: {text: "草稿已存入工作区", tone: "pending"},
  rescued: {text: "草稿已复制或另存", tone: "pending"},
  loading: {text: "正在读取正文", tone: "pending"},
  saved: {text: "正文已保存", tone: ""},
} as const;

export type EditorStatus = keyof typeof EDITOR_STATUS;
const statusPriority = Object.keys(EDITOR_STATUS) as EditorStatus[];

export class NavigationGuard {
  private readonly editors = new Set<EditorRegistration>();
  private readonly editorStatuses = new Map<string, EditorStatus>();
  private readonly statusListeners = new Set<() => void>();
  private editorStatus: EditorStatus | null = null;

  get hasEditors() {
    return this.editors.size > 0;
  }

  register(editor: EditorRegistration) {
    this.editors.add(editor);
    return () => { this.editors.delete(editor); };
  }

  saveFocused(focused: Element | null) {
    if (!focused) return;
    const dialog = focused.closest("dialog");
    let fallback: EditorRegistration | undefined;
    for (const editor of [...this.editors].reverse()) {
      const container = editor.container();
      if (!container || container.closest("dialog") !== dialog) continue;
      if (container.contains(focused)) {
        editor.save();
        return;
      }
      fallback ??= editor;
    }
    fallback?.save();
  }

  getEditorStatus = () => this.editorStatus;

  subscribeEditorStatus = (listener: () => void) => {
    this.statusListeners.add(listener);
    return () => { this.statusListeners.delete(listener); };
  };

  setEditorStatus(id: string, status: EditorStatus | null) {
    if (status) this.editorStatuses.set(id, status);
    else this.editorStatuses.delete(id);
    const statuses = new Set(this.editorStatuses.values());
    const next = statusPriority.find(value => statuses.has(value)) ?? null;
    if (next === this.editorStatus) return;
    this.editorStatus = next;
    for (const listener of this.statusListeners) listener();
  }

  async check() {
    for (const editor of [...this.editors].reverse()) {
      if (this.editors.has(editor) && !await editor.check()) return false;
    }
    return true;
  }
}
