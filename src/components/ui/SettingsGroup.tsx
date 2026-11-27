import React from "react";

interface SettingsGroupProps {
  title?: string;
  description?: string;
  /** Controls shown at the end of the title line. */
  actions?: React.ReactNode;
  children: React.ReactNode;
}

/**
 * A labelled block of setting rows: a small eyebrow title, then the rows,
 * separated by hairlines. No card and no box; the rows sit on the page.
 */
export const SettingsGroup: React.FC<SettingsGroupProps> = ({
  title,
  description,
  actions,
  children,
}) => {
  const hasHeader = Boolean(title || description || actions);
  return (
    <section>
      {hasHeader && (
        <div className="mb-1 flex items-end justify-between gap-4">
          <div className="min-w-0">
            {title && <h2 className="ty-eyebrow">{title}</h2>}
            {description && (
              <p className="mt-1 max-w-[70ch] text-[13px] text-muted">
                {description}
              </p>
            )}
          </div>
          {actions && <div className="shrink-0">{actions}</div>}
        </div>
      )}
      <div className="ty-rows">{children}</div>
    </section>
  );
};
