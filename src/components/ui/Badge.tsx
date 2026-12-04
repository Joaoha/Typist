import React from "react";
import { AlertTriangle, Check, X } from "lucide-react";

type BadgeTone = "positive" | "neutral" | "warning";

interface BadgeProps {
  children: React.ReactNode;
  variant?: "primary" | "success" | "secondary" | "status";
  /** For `status`: which state the badge reports. */
  tone?: BadgeTone;
  className?: string;
}

const statusTones: Record<BadgeTone, string> = {
  positive:
    "border-emerald-600/35 bg-emerald-600/10 text-emerald-700 dark:border-emerald-400/35 dark:bg-emerald-400/10 dark:text-emerald-300",
  neutral: "border-line bg-wash text-muted",
  warning:
    "border-amber-600/35 bg-amber-500/10 text-amber-700 dark:border-amber-400/35 dark:text-amber-300",
};

const statusIcons: Record<BadgeTone, React.ElementType> = {
  positive: Check,
  neutral: X,
  warning: AlertTriangle,
};

/**
 * A small text label. Deliberately not a pill: no fill and no outline.
 *
 * `status` is the exception, for state the user needs to read at a glance
 * (connected or not): a hairline-outlined, lightly tinted badge with an icon.
 */
const Badge: React.FC<BadgeProps> = ({
  children,
  variant = "primary",
  tone = "neutral",
  className = "",
}) => {
  if (variant === "status") {
    const Icon = statusIcons[tone];
    return (
      <span
        data-tone={tone}
        className={`inline-flex shrink-0 items-center gap-1 rounded-[5px] border px-1.5 py-px text-[11px] font-medium leading-4 whitespace-nowrap ${statusTones[tone]} ${className}`}
      >
        <Icon aria-hidden="true" size={11} strokeWidth={2.75} />
        {children}
      </span>
    );
  }

  const variantClasses = {
    primary: "text-accent-ink",
    success: "text-emerald-700 dark:text-emerald-400",
    secondary: "text-muted",
  };

  return (
    <span
      className={`inline-flex items-center text-[11px] font-semibold uppercase tracking-[0.06em] ${variantClasses[variant]} ${className}`}
    >
      {children}
    </span>
  );
};

export default Badge;
