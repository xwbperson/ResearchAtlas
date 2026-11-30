import { useEffect, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { Info } from "lucide-react";
import type { ActiveWorkspace } from "./api";

const LICENSES = [
  ["Tauri、tauri-plugin-dialog、clap、windows、biblatex、url", "Apache-2.0 OR MIT"],
  ["rusqlite、zip、pulldown-cmark、React、React DOM、Vite、react-markdown、KaTeX、rehype-highlight、lowlight", "MIT"],
  ["highlight.js", "BSD-3-Clause"],
  ["notify", "CC0-1.0"],
  ["lucide-react", "ISC"],
] as const;

export function About({workspace}: {workspace: ActiveWorkspace}) {
  const [version, setVersion] = useState("");
  useEffect(() => {
    let active = true;
    void getVersion().then(value => { if (active) setVersion(value); })
      .catch(() => { if (active) setVersion("无法读取"); });
    return () => { active = false; };
  }, []);

  return <section className="surface settings-section">
    <div className="section-title"><h2><Info size={18}/> 关于 ResearchAtlas</h2></div>
    <dl className="metadata-grid">
      <div><dt>应用版本</dt><dd>{version || "正在读取"}</dd></div>
      <div><dt>工作区数据版本</dt><dd>{workspace.info.schema_version}</dd></div>
      <div><dt>工作区修订</dt><dd>{workspace.info.workspace_revision ?? "不可用"}</dd></div>
      <div className="path-field"><dt>工作区 ID</dt><dd>{workspace.info.workspace_id}</dd></div>
    </dl>
    <p><a className="settings-link" href="#workspace-diagnostics">查看工作区诊断</a></p>
    <details className="dependency-licenses">
      <summary>主要开源依赖许可证</summary>
      <dl>{LICENSES.map(([dependencies, license]) => <div key={license}><dt>{license}</dt><dd>{dependencies}</dd></div>)}</dl>
    </details>
  </section>;
}
