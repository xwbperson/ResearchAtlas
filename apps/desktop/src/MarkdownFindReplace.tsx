import { useMemo, useState, type RefObject } from "react";
import { ChevronDown, ChevronUp, X } from "lucide-react";
import { Button } from "./components";

function countMatches(text: string, query: string) {
  if (!query) return 0;
  let count = 0;
  for (let index = text.indexOf(query); index !== -1; index = text.indexOf(query, index + query.length)) {
    count++;
  }
  return count;
}

function findMatch(text: string, query: string, anchor: number, forward: boolean) {
  if (!query) return -1;
  const first = text.indexOf(query);
  let last = -1;
  let previous = -1;
  for (let index = first; index !== -1; index = text.indexOf(query, index + query.length)) {
    if (forward && index >= anchor) return index;
    if (index + query.length <= anchor) previous = index;
    last = index;
  }
  return forward ? first : previous === -1 ? last : previous;
}

function revealMatch(field: HTMLTextAreaElement, start: number, end: number) {
  field.focus({preventScroll:true});
  field.setSelectionRange(start, end);
  const css = getComputedStyle(field);
  const mirror = document.createElement("div");
  const marker = document.createElement("span");
  Object.assign(mirror.style, {
    position: "fixed", top: "0", left: "0", visibility: "hidden", pointerEvents: "none",
    width: field.clientWidth + "px", padding: css.padding,
    font: css.font, letterSpacing: css.letterSpacing, tabSize: css.tabSize,
    whiteSpace: field.wrap === "off" ? "pre" : "pre-wrap", overflowWrap: css.overflowWrap,
  });
  const lineEnd = field.value.indexOf("\n", end);
  mirror.append(field.value.slice(0, start), marker, field.value.slice(start, lineEnd < 0 ? undefined : lineEnd));
  document.body.append(mirror);
  const markerBox = marker.getBoundingClientRect();
  const mirrorBox = mirror.getBoundingClientRect();
  const offset = markerBox.top - mirrorBox.top;
  if (offset < field.scrollTop || offset + markerBox.height > field.scrollTop + field.clientHeight) {
    field.scrollTop = offset - (field.clientHeight - markerBox.height) / 2;
  }
  if (field.wrap === "off") {
    const left = markerBox.left - mirrorBox.left;
    if (left < field.scrollLeft || left > field.scrollLeft + field.clientWidth - Number.parseFloat(css.paddingRight)) {
      field.scrollLeft = left - field.clientWidth / 3;
    }
  }
  mirror.remove();
}

export function MarkdownFindReplace({text, editor, searchField, onClose}: {
  text: string;
  editor: RefObject<HTMLTextAreaElement | null>;
  searchField: RefObject<HTMLInputElement | null>;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const [replacement, setReplacement] = useState("");
  const [notice, setNotice] = useState("");
  const count = useMemo(() => countMatches(text.replace(/\r\n?/g, "\n"), query), [text, query]);

  function navigate(forward: boolean) {
    const field = editor.current;
    if (!field || !count) return;
    const anchor = forward ? field.selectionEnd : field.selectionStart;
    const match = findMatch(field.value, query, anchor, forward);
    if (match >= 0) revealMatch(field, match, match + query.length);
  }

  function replace(all: boolean) {
    const field = editor.current;
    if (!field || !count || query === replacement) return;
    const source = field.value;
    let start = field.selectionStart;
    let end = field.selectionEnd;
    let inserted = replacement;
    if (all) {
      start = 0;
      end = source.length;
      inserted = source.replaceAll(query, () => replacement);
    } else if (source.slice(start, end) !== query) {
      start = findMatch(source, query, end, true);
      end = start + query.length;
    }
    if (start < 0) return;
    field.focus({preventScroll:true});
    field.setSelectionRange(start, end);
    // WebView2's editing commands put each replacement in the textarea's native undo history.
    const applied = inserted ? document.execCommand("insertText", false, inserted) : document.execCommand("delete");
    setNotice(applied ? `已替换 ${all ? count.toLocaleString() : 1} 处` : "当前编辑器未能完成替换");
  }

  return <section className="markdown-find" aria-label="正文查找替换">
    <label>查找<input ref={searchField} autoFocus value={query} onChange={event => {setQuery(event.target.value); setNotice("");}}
      onKeyDown={event => {
        if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); navigate(!event.shiftKey); }
      }}/></label>
    <label>替换为<input value={replacement} onChange={event => {setReplacement(event.target.value); setNotice("");}}/></label>
    <div className="markdown-find-actions">
      <Button icon={ChevronUp} onClick={() => navigate(false)} disabled={!count}>上一处</Button>
      <Button icon={ChevronDown} onClick={() => navigate(true)} disabled={!count}>下一处</Button>
      <Button onClick={() => replace(false)} disabled={!count || query === replacement}>替换一处</Button>
      <Button onClick={() => replace(true)} disabled={!count || query === replacement}>全部替换</Button>
      <Button icon={X} variant="ghost" aria-label="关闭查找替换" onClick={onClose}/>
    </div>
    <p className="muted" role="status">{notice || (query ? `${count.toLocaleString()} 处匹配` : "按原文匹配，区分大小写")}</p>
  </section>;
}
