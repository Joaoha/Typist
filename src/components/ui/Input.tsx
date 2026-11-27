import React from "react";

interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  variant?: "default" | "compact";
}

export const Input = React.forwardRef<HTMLInputElement, InputProps>(
  ({ className = "", variant = "default", disabled, ...props }, ref) => {
    const baseClasses =
      "px-3 text-sm bg-surface text-ink border border-line rounded-[9px] text-start transition-colors duration-150 placeholder:text-muted";

    const interactiveClasses = disabled
      ? "opacity-60 cursor-not-allowed"
      : "hover:border-ink/30 focus:outline-none focus:border-accent-ink";

    const variantClasses = {
      default: "h-[34px]",
      compact: "h-[30px]",
    } as const;

    return (
      <input
        ref={ref}
        className={`${baseClasses} ${variantClasses[variant]} ${interactiveClasses} ${className}`}
        disabled={disabled}
        {...props}
      />
    );
  },
);

Input.displayName = "Input";
