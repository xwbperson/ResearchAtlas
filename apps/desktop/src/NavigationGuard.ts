type EditorCheck = () => Promise<boolean>;

export class NavigationGuard {
  private readonly editors = new Set<EditorCheck>();

  get hasEditors() {
    return this.editors.size > 0;
  }

  register(check: EditorCheck) {
    this.editors.add(check);
    return () => { this.editors.delete(check); };
  }

  async check() {
    for (const check of [...this.editors].reverse()) {
      if (this.editors.has(check) && !await check()) return false;
    }
    return true;
  }
}
