import React from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight } from "lucide-react";
import type { InsightsSummary } from "@/bindings";
import { formatCompact } from "./feedFormat";

interface StatsStripProps {
  insights: InsightsSummary | null;
  onOpenInsights?: () => void;
}

const Stat: React.FC<{ value: string; label: string }> = ({ value, label }) => (
  <div className="flex items-baseline gap-2 min-w-0">
    <span className="text-2xl font-semibold tabular-nums tracking-tight">
      {value}
    </span>
    <span className="text-sm text-mid-gray truncate">{label}</span>
  </div>
);

/** Total words, speed and streak at a glance, Wispr-style. */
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
    <div className="rounded-xl border border-mid-gray/20 bg-mid-gray/5 px-6 py-5 flex flex-wrap items-center gap-x-10 gap-y-3">
      <Stat value={words} label={t("home.stats.totalWords")} />
      <Stat value={wpm} label={t("home.stats.wpm")} />
      <Stat
        value={streak}
        label={t("home.stats.streak", {
          count: insights?.current_streak_days ?? 0,
        })}
      />
      {onOpenInsights && (
        <button
          type="button"
          onClick={onOpenInsights}
          className="ms-auto flex items-center gap-1 text-sm text-mid-gray hover:text-text transition-colors cursor-pointer"
        >
          {t("home.stats.seeInsights")}
          <ArrowRight size={14} className="rtl:rotate-180" />
        </button>
      )}
    </div>
  );
};
