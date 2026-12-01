import { useEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { X, type LucideIcon } from "lucide-react";

export function Button({ icon: Icon, variant = "secondary", className = "", children, ...props }:
  ButtonHTMLAttributes<HTMLButtonElement> & { icon?: LucideIcon; variant?: "primary" | "secondary" | "ghost" | "danger" }) {
  return <button type="button" className={["button", "button-" + variant, className].join(" ")} {...props}>
    {Icon && <Icon size={16} strokeWidth={1.8} />}
    {children}
  </button>;
}

export function Pagination({page, pages, onChange, label, disabled = false}: {
  page: number; pages: number; onChange: (page: number) => void; label: string; disabled?: boolean;
}) {
  if (pages <= 1) return null;
  return <nav className="pagination" aria-label={label}>
    <Button disabled={disabled || page === 0} onClick={() => onChange(page - 1)}>上一页</Button>
    <span className="muted" aria-live="polite">{page + 1} / {pages} 页</span>
    <Button disabled={disabled || page + 1 >= pages} onClick={() => onChange(page + 1)}>下一页</Button>
  </nav>;
}

export function Modal({ title, children, onClose, wide = false, className = "" }:
  { title: string; children: ReactNode; onClose: () => void; wide?: boolean; className?: string }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return <dialog ref={ref} className={["modal", wide && "modal-wide", className].filter(Boolean).join(" ")}
    aria-label={title} onCancel={event => { event.preventDefault(); onClose(); }}>
    <div className="modal-frame">
      <header className="modal-header">
        <h2>{title}</h2>
        <Button icon={X} variant="ghost" onClick={onClose} aria-label="关闭" />
      </header>
      {children}
    </div>
  </dialog>;
}

export function Empty({ icon: Icon, title, children, action }: {
  icon: LucideIcon; title: string; children?: ReactNode; action?: ReactNode;
}) {
  return <div className="empty-state">
    <span className="empty-icon"><Icon size={25} strokeWidth={1.6}/></span>
    <h3>{title}</h3>
    {children && <div className="muted">{children}</div>}
    {action}
  </div>;
}

export function Status({ children, state = "" }: { children: ReactNode; state?: string }) {
  return <span className={"status-label " + state}><span aria-hidden="true" />{children}</span>;
}
