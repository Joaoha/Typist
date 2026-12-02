import React, { useEffect, useId } from "react";
import { useTranslation } from "react-i18next";
import { AlertTriangle } from "lucide-react";
import { Button } from "./Button";
import { useDialogFocus } from "@/hooks/useDialogFocus";
import {
  registerConfirmHost,
  settleConfirm,
  useConfirmStore,
  type ConfirmOptions,
} from "@/hooks/useConfirm";

interface ConfirmDialogProps extends ConfirmOptions {
  onClose: (confirmed: boolean) => void;
}

/**
 * A modal yes/no question in the app's own style. Focus is trapped inside;
 * Escape or a click outside cancels. Destructive questions start on Cancel
 * and confirm with the danger button.
 */
export const ConfirmDialog: React.FC<ConfirmDialogProps> = ({
  title,
  message,
  confirmLabel,
  cancelLabel,
  destructive = false,
  onClose,
}) => {
  const { t } = useTranslation();
  const titleId = useId();
  const messageId = useId();
  const dialogRef = useDialogFocus<HTMLDivElement>(() => onClose(false));

  return (
    <div
      data-testid="confirm-dialog-backdrop"
      className="fixed inset-0 z-[70] flex items-center justify-center bg-black/35 p-4 dark:bg-black/60"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose(false);
      }}
    >
      <div
        ref={dialogRef}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={messageId}
        tabIndex={-1}
        data-testid="confirm-dialog"
        className="max-h-full w-[420px] max-w-full overflow-y-auto rounded-2xl border border-line bg-surface p-6 text-ink shadow-2xl focus:outline-none"
      >
        <div className="flex items-start gap-3">
          {destructive && (
            <AlertTriangle
              aria-hidden="true"
              size={20}
              className="mt-0.5 shrink-0 text-red-600 dark:text-red-400"
            />
          )}
          <div className="min-w-0">
            <h2 id={titleId} className="ty-display text-[19px]">
              {title}
            </h2>
            <p
              id={messageId}
              className="mt-1.5 whitespace-pre-line text-sm text-muted"
            >
              {message}
            </p>
          </div>
        </div>
        <div className="mt-6 flex justify-end gap-2">
          <Button
            variant="secondary"
            data-testid="confirm-dialog-cancel"
            data-autofocus={destructive ? true : undefined}
            onClick={() => onClose(false)}
          >
            {cancelLabel ?? t("common.cancel")}
          </Button>
          <Button
            variant={destructive ? "danger" : "primary"}
            data-testid="confirm-dialog-confirm"
            data-autofocus={destructive ? undefined : true}
            onClick={() => onClose(true)}
          >
            {confirmLabel ?? t("common.confirm")}
          </Button>
        </div>
      </div>
    </div>
  );
};

/**
 * Renders the confirmation asked for through `useConfirm()`. Mount once,
 * above the app.
 */
export const ConfirmDialogHost: React.FC = () => {
  const current = useConfirmStore((state) => state.queue[0]);

  useEffect(() => registerConfirmHost(), []);

  if (!current) return null;
  const { id } = current;
  return (
    // Keyed so each question gets fresh focus handling.
    <ConfirmDialog
      key={id}
      title={current.title}
      message={current.message}
      confirmLabel={current.confirmLabel}
      cancelLabel={current.cancelLabel}
      destructive={current.destructive}
      onClose={(confirmed) => settleConfirm(id, confirmed)}
    />
  );
};

export default ConfirmDialog;
