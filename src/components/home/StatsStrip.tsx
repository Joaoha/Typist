import React from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight } from "lucide-react";
import type { InsightsSummary } from "@/bindings";
import { formatCompact } from "./feedFormat";

interface StatsStripProps {
  insights: InsightsSummary | null;
  onOpenInsights?: () => void;
}

const Figure: React.FC<{ value: string; label: string; first?: boolean }> = ({
  value,
  label,
  first = false,
}) => (
  <div className={`min-w-0 ${first ? "" : "border-s border-line ps-8"}`}>
    <div className="ty-display truncate text-[34px] leading-none tabular-nums">
      {value}
    </div>
    <div className="mt-2 truncate text-muted">{label}</div>
  </div>
);

/** Total words, speed and streak: three figures divided by hairlines. */
export const StatsStrip: React.FC<StatsStripProps> = ({
  insights,
  onOpenInsights,
}) => {
  const { t, i18n } = useTranslation();
  const placeholder = "–";
  const words = insights
    ? formatCompact(insights.total_words, i18n.language)
    : placeholder;
  const wpm = insights
    ? Math.round(insights.average_wpm).toLocaleString(i18n.language)
    : placeholder;
  const streak = insights
    ? insights.current_streak_days.toLocaleString(i18n.language)
    : placeholder;

  return (
    <div className="border-b border-line pb-8">
      <div data-testid="home-figures" className="grid grid-cols-3">
        <Figure first value={words} label={t("home.stats.totalWords")} />
        <Figure value={wpm} label={t("home.stats.wpm")} />
        <Figure
          value={streak}
          label={t("home.stats.streak", {
            count: insights?.current_streak_days ?? 0,
          })}
        />
      </div>
      {onOpenInsights && (
        <button
          type="button"
          onClick={onOpenInsights}
          className="mt-5 flex items-center gap-1 text-[13px] text-muted hover:text-ink transition-colors cursor-pointer"
        >
          {t("home.stats.seeInsights")}
          <ArrowRight size={14} className="rtl:rotate-180" />
        </button>
      )}
    </div>
  );
};
