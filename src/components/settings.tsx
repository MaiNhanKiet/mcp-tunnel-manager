import type { ReactNode } from "react";

/** A titled settings card. `footer` renders a right-aligned action bar (e.g. Save). */
export function SettingCard({ icon, title, desc, aside, footer, children, className = "" }: {
  icon?: ReactNode; title: string; desc?: ReactNode; aside?: ReactNode; footer?: ReactNode; children: ReactNode; className?: string;
}) {
  return <section className={`setting-card ${className}`}>
    <header className="setting-card-head">
      <div>
        <h2>{icon}{title}</h2>
        {desc && <p>{desc}</p>}
      </div>
      {aside}
    </header>
    <div className="setting-card-body">{children}</div>
    {footer && <footer className="setting-card-foot">{footer}</footer>}
  </section>;
}

/**
 * One setting: label + help text on the left, control on the right.
 * `stack` puts the control under the text (for wide inputs such as paths).
 */
export function SettingRow({ title, desc, htmlFor, stack = false, children }: {
  title: ReactNode; desc?: ReactNode; htmlFor?: string; stack?: boolean; children: ReactNode;
}) {
  return <div className={`setting-row ${stack ? "stack" : ""}`}>
    <div className="setting-text">
      {htmlFor ? <label htmlFor={htmlFor}>{title}</label> : <span className="setting-title">{title}</span>}
      {desc && <p>{desc}</p>}
    </div>
    <div className="setting-control">{children}</div>
  </div>;
}
