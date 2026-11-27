import { createContext, useContext, useEffect, useState, type ReactNode } from "react";

type Theme = "light" | "dark" | "system";
type FontSize = "small" | "standard" | "large";
export type EditorMode = "read" | "edit" | "split";

interface Preferences {
  theme: Theme;
  fontSize: FontSize;
  editorMode: EditorMode;
  wrapMarkdown: boolean;
  autoSave: boolean;
  compactTree: boolean;
  compactTables: boolean;
}

const STORAGE_KEY = "researchatlas.interface.v1";
const DEFAULTS: Preferences = {
  theme: "light", fontSize: "standard", editorMode: "read",
  wrapMarkdown: true, autoSave: true, compactTree: false, compactTables: false,
};

function loadPreferences(): Preferences {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null") as Partial<Preferences> | null;
    const theme = saved?.theme ?? localStorage.getItem("researchatlas.theme.v1");
    return {
      theme: theme === "dark" || theme === "system" || theme === "light" ? theme : DEFAULTS.theme,
      fontSize: saved?.fontSize === "small" || saved?.fontSize === "large" ? saved.fontSize : DEFAULTS.fontSize,
      editorMode: saved?.editorMode === "split" || saved?.editorMode === "edit" ? saved.editorMode : DEFAULTS.editorMode,
      wrapMarkdown: saved?.wrapMarkdown !== false,
      autoSave: saved?.autoSave !== false,
      compactTree: saved?.compactTree === true,
      compactTables: saved?.compactTables === true,
    };
  } catch {
    return DEFAULTS;
  }
}

const PreferencesContext = createContext({
  preferences: DEFAULTS,
  update: (_patch: Partial<Preferences>) => {},
});

export function InterfacePreferencesProvider({children}: {children: ReactNode}) {
  const [preferences, setPreferences] = useState(loadPreferences);
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = preferences.theme;
    root.dataset.fontSize = preferences.fontSize;
    root.dataset.treeDensity = preferences.compactTree ? "compact" : "standard";
    root.dataset.tableDensity = preferences.compactTables ? "compact" : "standard";
    try { localStorage.setItem(STORAGE_KEY, JSON.stringify(preferences)); }
    catch { /* Keep the new values for the current window if storage is unavailable. */ }
  }, [preferences]);
  return <PreferencesContext.Provider value={{
    preferences, update: patch => setPreferences(current => ({...current, ...patch})),
  }}>{children}</PreferencesContext.Provider>;
}

export function useInterfacePreferences() {
  return useContext(PreferencesContext);
}

export function InterfaceSettings() {
  const {preferences, update} = useInterfacePreferences();
  return <section className="surface settings-section">
    <div className="section-title"><h2>界面与编辑</h2></div>
    <div className="interface-settings">
      <label className="toolbar-label">主题<select value={preferences.theme} onChange={event => update({theme:event.target.value as Theme})}>
        <option value="light">浅色</option><option value="dark">深色</option><option value="system">跟随系统</option>
      </select></label>
      <label className="toolbar-label">界面字号<select value={preferences.fontSize} onChange={event => update({fontSize:event.target.value as FontSize})}>
        <option value="small">小</option><option value="standard">标准</option><option value="large">大</option>
      </select></label>
      <label className="toolbar-label">打开正文时<select value={preferences.editorMode} onChange={event => update({editorMode:event.target.value as EditorMode})}>
        <option value="read">阅读</option><option value="edit">编辑</option><option value="split">分栏</option>
      </select></label>
    </div>
    <div className="interface-settings interface-toggles">
      <label><input type="checkbox" checked={preferences.wrapMarkdown} onChange={event => update({wrapMarkdown:event.target.checked})}/> Markdown 编辑区自动换行</label>
      <label><input type="checkbox" checked={preferences.autoSave} onChange={event => update({autoSave:event.target.checked})}/> 编辑时自动保存</label>
      <label><input type="checkbox" checked={preferences.compactTree} onChange={event => update({compactTree:event.target.checked})}/> 紧凑分类树</label>
      <label><input type="checkbox" checked={preferences.compactTables} onChange={event => update({compactTables:event.target.checked})}/> 紧凑数据表格</label>
    </div>
  </section>;
}
