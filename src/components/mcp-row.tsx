import { useId, useState, type ReactNode } from "react";
import { ChevronDown, TriangleAlert } from "lucide-react";

/** Friendly letter tile; the tint is stable per name so a server keeps its colour. */
export function Avatar({ name }: { name: string }) {
  const tone = [...name].reduce((sum, c) => sum + c.charCodeAt(0), 0) % 5;
  return <span className={`avatar tone-${tone}`} aria-hidden="true">{(name.trim()[0] ?? "?").toUpperCase()}</span>;
}

/**
 * One calm line per MCP: what it is, its state and at most one action.
 * The name button stretches over the whole line, so clicking anywhere opens the rest.
 */
export function McpRow({ name, off = false, defaultOpen = false, meta, issue, side, children }: { name: string; off?: boolean; defaultOpen?: boolean; meta: ReactNode; issue?: ReactNode; side: ReactNode; children: ReactNode }) {
  const [open, setOpen] = useState(defaultOpen);
  const id = useId();
  return <article className={`mcp-row${off ? " is-off" : ""}${open ? " is-open" : ""}`} aria-label={name}>
    <div className="mcp-row-head">
      <Avatar name={name}/>
      <div className="mcp-row-text">
        <button type="button" className="mcp-row-toggle" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>{name}</button>
        <div className="mcp-row-meta">{meta}</div>
        {issue && !open && <p className="mcp-row-issue"><TriangleAlert size={14}/><span>{issue}</span></p>}
      </div>
      <div className="mcp-row-side">{side}</div>
      <ChevronDown className="mcp-row-chevron" size={18} aria-hidden="true"/>
    </div>
    <div id={id} className="mcp-row-detail" hidden={!open}>{open && children}</div>
  </article>;
}

export function McpDetail({ label, action, children }: { label: string; action?: ReactNode; children: ReactNode }) {
  return <div className="mcp-detail"><b>{label}</b><div className="mcp-detail-value">{children}</div>{action}</div>;
}
