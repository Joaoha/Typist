import React from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft } from "lucide-react";
import { Button } from "../../ui/Button";

interface MeetingViewBarProps {
  onBack: () => void;
  /** Quiet controls at the end of the line. */
  children?: React.ReactNode;
}

/**
 * The quiet line above a single meeting (live or saved): the way back to the
 * list, and the secondary actions that would crowd the page header.
 */
export const MeetingViewBar: React.FC<MeetingViewBarProps> = ({
  onBack,
  children,
}) => {
  const { t } = useTranslation();
  return (
    <div className="-mt-3 mb-6 flex min-h-7 items-center justify-between gap-4 text-muted">
      <Button
        variant="ghost"
        size="sm"
        data-testid="meeting-back"
        onClick={onBack}
        className="-ms-2.5"
      >
        <ArrowLeft width={14} height={14} className="rtl:rotate-180" />
        {t("settings.meetings.detail.back")}
      </Button>
      {children && (
        <div className="flex min-w-0 items-center gap-1">{children}</div>
      )}
    </div>
  );
};
