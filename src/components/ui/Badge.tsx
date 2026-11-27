import React from "react";

interface BadgeProps {
  children: React.ReactNode;
  variant?: "primary" | "success" | "secondary";
  className?: string;
}

/** A small text label. Deliberately not a pill: no fill and no outline. */
const Badge: React.FC<BadgeProps> = ({
  children,
  variant = "primary",
  className = "",
}) => {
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
