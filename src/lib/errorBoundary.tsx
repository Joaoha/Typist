import React, { Component, ErrorInfo, ReactNode } from "react";
import { useTranslation } from "react-i18next";

type ErrorBoundaryProps = {
  children: ReactNode;
  fallback?: ReactNode;
};

interface ErrorBoundaryState {
  hasError: boolean;
  error: Error | null;
}

class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  constructor(props: ErrorBoundaryProps) {
    super(props);
    this.state = { hasError: false, error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { hasError: true, error };
  }

  componentDidCatch(error: Error, errorInfo: ErrorInfo): void {
    console.error("Uncaught error:", error, errorInfo);
  }

  private handleReset = (): void => {
    this.setState({ hasError: false, error: null });
    window.location.reload();
  };

  render(): ReactNode {
    if (this.state.hasError) {
      if (this.props.fallback) {
        return this.props.fallback;
      }

      return (
        <ErrorFallback error={this.state.error} onReset={this.handleReset} />
      );
    }

    return this.props.children;
  }
}

const ErrorFallback: React.FC<{
  error: Error | null;
  onReset: () => void;
}> = ({ error, onReset }) => {
  const { t } = useTranslation();

  return (
    <div className="h-screen flex items-center justify-center bg-background px-4">
      <div className="max-w-md w-full text-center">
        <h2 className="ty-display text-[21px] mb-2">
          {t("errors.appCrashed", { defaultValue: "Something went wrong" })}
        </h2>
        <p className="text-sm text-muted mb-4">
          {error?.message ||
            t("errors.anErrorOccurred", {
              defaultValue: "An unexpected error occurred.",
            })}
        </p>
        <button
          onClick={onReset}
          className="h-[34px] px-3.5 bg-accent text-on-accent rounded-[9px] text-sm font-medium cursor-pointer transition-colors hover:bg-[color-mix(in_srgb,var(--accent)_88%,#000)]"
        >
          {t("errors.reloadApp", { defaultValue: "Reload App" })}
        </button>
      </div>
    </div>
  );
};

export default ErrorBoundary;
