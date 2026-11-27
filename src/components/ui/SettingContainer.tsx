import React from "react";

interface SettingContainerProps {
  title: string;
  description: string;
  children: React.ReactNode;
  /**
   * Kept for callers. Descriptions are always shown under the label now, so
   * both modes render the same row.
   */
  descriptionMode?: "inline" | "tooltip";
  /** Kept for callers. Rows look the same inside and outside a group. */
  grouped?: boolean;
  layout?: "horizontal" | "stacked";
  disabled?: boolean;
  /** Kept for callers; there is no tooltip any more. */
  tooltipPosition?: "top" | "bottom";
}

/**
 * One setting row: label and description on the left, the control on the
 * right. `layout="stacked"` puts the control underneath instead, for wide
 * controls. Hairlines between rows come from the surrounding `SettingsGroup`.
 */
export const SettingContainer: React.FC<SettingContainerProps> = ({
  title,
  description,
  children,
  layout = "horizontal",
  disabled = false,
}) => {
  const text = (
    <div className={`min-w-0 ${disabled ? "opacity-50" : ""}`}>
      <h3 className="font-medium">{title}</h3>
      {description && (
        <p className="max-w-[60ch] text-[13px] text-muted">{description}</p>
      )}
    </div>
  );

  if (layout === "stacked") {
    return (
      <div className="px-4 py-3">
        {text}
        <div className="mt-2 w-full">{children}</div>
      </div>
    );
  }

  return (
    <div className="flex min-h-[64px] items-center justify-between gap-6 px-4 py-3">
      {text}
      <div className="relative shrink-0">{children}</div>
    </div>
  );
};
