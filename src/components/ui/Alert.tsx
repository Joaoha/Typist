import React from "react";
import { AlertCircle, AlertTriangle, Info, CheckCircle } from "lucide-react";

type AlertVariant = "error" | "warning" | "info" | "success";

interface AlertProps {
  variant?: AlertVariant;
  /** When true, drops the outline for use as a row inside a group */
  contained?: boolean;
  children: React.ReactNode;
  className?: string;
}

/* The notice itself stays neutral: only the icon carries the colour. */
const iconColours: Record<AlertVariant, string> = {
  error: "text-red-600 dark:text-red-400",
  warning: "text-amber-600 dark:text-amber-400",
  info: "text-accent-ink",
  success: "text-emerald-600 dark:text-emerald-400",
};

const variantIcons: Record<AlertVariant, React.ElementType> = {
  error: AlertCircle,
  warning: AlertTriangle,
  info: Info,
  success: CheckCircle,
};

export const Alert: React.FC<AlertProps> = ({
  variant = "error",
  contained = false,
  children,
  className = "",
}) => {
  const Icon = variantIcons[variant];

  return (
    <div
      className={`flex items-start gap-3 ${
        contained ? "px-4 py-3" : "rounded-lg border border-line bg-surface p-4"
      } ${className}`}
    >
      <Icon className={`mt-0.5 h-5 w-5 shrink-0 ${iconColours[variant]}`} />
      <p className="text-sm text-ink">{children}</p>
    </div>
  );
};
