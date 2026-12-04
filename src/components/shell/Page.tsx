import React from "react";

export interface PageProps {
  /** The page title. Sits on the same baseline on every page. */
  title: React.ReactNode;
  /** One muted line under the title. A plain string is truncated to fit. */
  sub?: React.ReactNode;
  /** Right-aligned controls in the header (search, the primary action). */
  actions?: React.ReactNode;
  children: React.ReactNode;
}

/**
 * One frame for every page: the same centred column, the same header height
 * and the same title position. The scroll area always reserves its scrollbar,
 * so nothing shifts sideways when you move between pages.
 *
 * Pages render this as their root and put their content inside it. Do not add
 * another max-width wrapper or page heading inside.
 *
 * The title hangs from the top of the 104px header rather than sitting on its
 * bottom edge, so it does not move when a page has no sub-line.
 */
export const Page: React.FC<PageProps> = ({
  title,
  sub,
  actions,
  children,
}) => (
  <div
    data-testid="page"
    className="min-h-0 flex-1 overflow-y-auto [scrollbar-gutter:stable]"
  >
    <div className="mx-auto w-full max-w-[1440px] px-10 2xl:px-14 pb-16">
      <header className="flex h-[104px] items-start justify-between gap-6 border-b border-line pt-[26px]">
        <div className="min-w-0">
          <h1
            data-testid="page-title"
            className="ty-display truncate text-[26px] leading-[33px]"
          >
            {title}
          </h1>
          {sub && (
            <div className="mt-1 flex min-w-0 items-center gap-2 text-muted">
              {typeof sub === "string" ? (
                <span className="truncate" title={sub}>
                  {sub}
                </span>
              ) : (
                sub
              )}
            </div>
          )}
        </div>
        {actions && (
          <div className="flex shrink-0 items-center gap-2 self-end pb-5">
            {actions}
          </div>
        )}
      </header>
      <div className="pt-8">{children}</div>
    </div>
  </div>
);

export default Page;
