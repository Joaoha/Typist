import React from "react";

interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?:
    | "primary"
    | "primary-soft"
    | "secondary"
    | "danger"
    | "danger-ghost"
    | "ghost";
  size?: "sm" | "md" | "lg";
}

/**
 * `primary` is the accent-filled button: use it for the single main action
 * on a page. Everything else is `secondary` (outlined) or `ghost` (quiet).
 */
export const Button: React.FC<ButtonProps> = ({
  children,
  className = "",
  variant = "primary",
  size = "md",
  ...props
}) => {
  const baseClasses =
    "inline-flex items-center justify-center gap-2 font-medium whitespace-nowrap border transition-colors cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent-ink/60 disabled:opacity-50 disabled:cursor-not-allowed";

  const variantClasses = {
    primary:
      "text-on-accent bg-accent border-accent hover:bg-[color-mix(in_srgb,var(--accent)_88%,#000)] hover:border-transparent",
    "primary-soft": "text-ink bg-wash border-transparent hover:bg-ink/10",
    secondary: "text-ink bg-surface border-line hover:border-ink/30",
    danger:
      "text-white bg-red-700 border-red-700 hover:bg-red-800 hover:border-red-800",
    "danger-ghost":
      "text-red-700 dark:text-red-400 bg-transparent border-transparent hover:bg-red-500/10",
    ghost:
      "text-current bg-transparent border-transparent hover:bg-wash hover:text-ink",
  };

  const sizeClasses = {
    sm: "h-7 px-2.5 text-xs rounded-[7px]",
    md: "h-[34px] px-3.5 text-sm rounded-[9px]",
    lg: "h-10 px-4 text-base rounded-[9px]",
  };

  return (
    <button
      className={`${baseClasses} ${variantClasses[variant]} ${sizeClasses[size]} ${className}`}
      {...props}
    >
      {children}
    </button>
  );
};
