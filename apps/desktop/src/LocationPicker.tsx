import { useMemo, useState, type ReactNode } from "react";
import { Pagination } from "./components";

const pageSize = 100;

function searchText(text: string) {
  return text.trim().normalize("NFKC").toLocaleLowerCase();
}

export function LocationPicker({name, choices, value, onChange, disabled, required, children}: {
  name: string;
  choices: readonly {id: string; title: string}[];
  value: string;
  onChange: (id: string) => void;
  disabled?: boolean;
  required?: boolean;
  children: ReactNode;
}) {
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const term = searchText(query);
  const searchIndex = useMemo(() => choices.map(choice => ({...choice, searchable: searchText(choice.title)})), [choices]);
  const matches = useMemo(() => term ? searchIndex.filter(choice => choice.searchable.includes(term)) : choices,
    [choices, searchIndex, term]);
  const pages = Math.max(1, Math.ceil(matches.length / pageSize));
  const index = Math.min(page, pages - 1);
  const visible = matches.slice(index * pageSize, (index + 1) * pageSize);
  const current = visible.some(choice => choice.id === value) ? undefined : choices.find(choice => choice.id === value);

  return <>
    {(choices.length > 20 || query) && <label>查找{name}
      <input type="search" value={query} disabled={disabled} placeholder="输入名称或上级路径"
        onChange={event => { setQuery(event.target.value); setPage(0); }}/>
    </label>}
    {term && matches.length === 0 && <p className="muted" role="status">没有匹配的位置，已选位置会继续保留。</p>}
    <label>{name}<select value={value} disabled={disabled} required={required} onChange={event => onChange(event.target.value)}>
      {children}
      {current && <option value={current.id}>{current.title}</option>}
      {visible.map(choice => <option key={choice.id} value={choice.id}>{choice.title}</option>)}
    </select></label>
    <Pagination page={index} pages={pages} label={`${name}分页`} onChange={setPage} disabled={disabled}/>
  </>;
}
