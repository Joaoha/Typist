import React, { useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { InsightsSummary } from "@/bindings";
import { useInsights } from "@/hooks/useInsights";
import { formatCompact, parseDateKey } from "../home/feedFormat";
import { buildHeatmap } from "./heatmap";

const LEVEL_CLASSES = [
  "bg-mid-gray/15",
  "bg-logo-primary/30",
  "bg-logo-primary/55",
  "bg-logo-primary/80",
  "bg-logo-primary",
];

const Card: React.FC<{
  title?: string;
  className?: string;
  children: React.ReactNode;
}> = ({ title, className = "", children }) => (
  <section
    className={`rounded-xl border border-mid-gray/20 bg-background p-5 flex flex-col gap-4 ${className}`}
  >
    {title && (
      <h2 className="text-xs font-semibold uppercase tracking-wider text-mid-gray">
        {title}
      </h2>
    )}
    {children}
  </section>
);

const StatCard: React.FC<{
  label: string;
  value: string;
  unit?: string;
  hint?: string;
}> = ({ label, value, unit, hint }) => (
  <div
    className="rounded-xl border border-mid-gray/20 bg-mid-gray/5 px-4 py-4 flex flex-col gap-1 min-w-0"
    title={hint}
  >
    <span className="text-xs text-mid-gray truncate">{label}</span>
    <span className="flex items-baseline gap-1.5">
      <span className="text-2xl font-semibold tabular-nums tracking-tight truncate">
        {value}
      </span>
      {unit && <span className="text-sm text-mid-gray">{unit}</span>}
    </span>
  </div>
);

const formatHour = (hour: number, locale: string): string =>
  new Intl.DateTimeFormat(locale, { hour: "numeric" }).format(
    new Date(2000, 0, 1, hour),
  );

const Heatmap: React.FC<{ insights: InsightsSummary }> = ({ insights }) => {
  const { t, i18n } = useTranslation();
  const weeks = useMemo(
    () => buildHeatmap(insights.daily_activity, insights.today),
    [insights.daily_activity, insights.today],
  );
  const dateFormatter = useMemo(
    () =>
      new Intl.DateTimeFormat(i18n.language, {
        weekday: "short",
        month: "short",
        day: "numeric",
        year: "numeric",
      }),
    [i18n.language],
  );
  const monthFormatter = useMemo(
    () => new Intl.DateTimeFormat(i18n.language, { month: "short" }),
    [i18n.language],
  );
  const activeDays = insights.daily_activity.length;

  return (
    <Card title={t("insights.heatmap.title")}>
      <div className="overflow-x-auto pb-1">
        <div className="inline-flex flex-col gap-1 min-w-max">
          <div className="flex gap-[2px] h-4 text-[10px] text-mid-gray">
            {weeks.map((week, i) => {
              const first = parseDateKey(week[0].date);
              const showMonth =
                i === 0 ||
                first.getMonth() !==
                  parseDateKey(weeks[i - 1][0].date).getMonth();
              return (
                <span key={week[0].date} className="w-[10px] overflow-visible">
                  {showMonth && i < weeks.length - 2
                    ? monthFormatter.format(first)
                    : ""}
                </span>
              );
            })}
          </div>
          <div
            className="flex gap-[2px]"
            role="img"
            aria-label={t("insights.heatmap.title")}
          >
            {weeks.map((week) => (
              <div key={week[0].date} className="flex flex-col gap-[2px]">
                {week.map((cell) => (
                  <div
                    key={cell.date}
                    className={`w-[10px] h-[10px] rounded-[2px] ${
                      cell.inRange ? LEVEL_CLASSES[cell.level] : "opacity-0"
                    }`}
                    title={
                      cell.inRange
                        ? t("insights.heatmap.cell", {
                            count: cell.words,
                            date: dateFormatter.format(parseDateKey(cell.date)),
                          })
                        : undefined
                    }
                  />
                ))}
              </div>
            ))}
          </div>
        </div>
      </div>
      <div className="flex items-center justify-between text-xs text-mid-gray">
        <span>{t("insights.heatmap.activeDays", { count: activeDays })}</span>
        <span className="flex items-center gap-1">
          {t("insights.heatmap.less")}
          {LEVEL_CLASSES.map((cls) => (
            <span
              key={cls}
              className={`w-[10px] h-[10px] rounded-[2px] ${cls}`}
            />
          ))}
          {t("insights.heatmap.more")}
        </span>
      </div>
    </Card>
  );
};

const TopApps: React.FC<{ insights: InsightsSummary }> = ({ insights }) => {
  const { t } = useTranslation();
  const max = insights.top_apps.reduce((m, a) => Math.max(m, a.dictations), 0);
  return (
    <Card title={t("insights.topApps.title")}>
      {insights.top_apps.length === 0 ? (
        <p className="text-sm text-mid-gray">{t("insights.topApps.empty")}</p>
      ) : (
        <ul className="flex flex-col gap-3">
          {insights.top_apps.map((app) => (
            <li key={app.name} className="flex flex-col gap-1">
              <div className="flex items-baseline justify-between gap-2 text-sm">
                <span className="font-medium truncate">{app.name}</span>
                <span className="text-xs text-mid-gray shrink-0">
                  {t("insights.topApps.dictations", { count: app.dictations })}
                </span>
              </div>
              <div className="h-1.5 rounded-full bg-mid-gray/15 overflow-hidden">
                <div
                  className="h-full rounded-full bg-logo-primary"
                  style={{
                    width: `${max > 0 ? (app.dictations / max) * 100 : 0}%`,
                  }}
                />
              </div>
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
};

const ActiveHours: React.FC<{ insights: InsightsSummary }> = ({ insights }) => {
  const { t, i18n } = useTranslation();
  const hours = insights.hourly_activity;
  const max = hours.reduce((m, v) => Math.max(m, v), 0);
  const peak = max > 0 ? hours.indexOf(max) : -1;
  return (
    <Card title={t("insights.hours.title")}>
      <p className="text-sm text-mid-gray">
        {peak >= 0
          ? t("insights.hours.peak", { hour: formatHour(peak, i18n.language) })
          : t("insights.hours.none")}
      </p>
      <div className="flex items-end gap-[3px] h-24">
        {hours.map((count, hour) => (
          <div
            key={hour}
            className="flex-1 h-full flex items-end"
            title={t("insights.hours.bar", {
              count,
              hour: formatHour(hour, i18n.language),
            })}
          >
            <div
              className={`w-full rounded-t-sm ${
                hour === peak ? "bg-logo-primary" : "bg-logo-primary/40"
              }`}
              style={{
                height: `${max > 0 ? Math.max((count / max) * 100, count > 0 ? 4 : 0) : 0}%`,
              }}
            />
          </div>
        ))}
      </div>
      <div className="flex justify-between text-[10px] text-mid-gray">
        {[0, 6, 12, 18, 23].map((hour) => (
          <span key={hour}>{formatHour(hour, i18n.language)}</span>
        ))}
      </div>
    </Card>
  );
};

export const InsightsView: React.FC = () => {
  const { t, i18n } = useTranslation();
  const { insights, loading, error } = useInsights();
  const locale = i18n.language;

  let body: React.ReactNode;
  if (loading && !insights) {
    body = <Message>{t("insights.loading")}</Message>;
  } else if (!insights) {
    body = (
      <Message>{error ? t("insights.error") : t("insights.empty")}</Message>
    );
  } else if (insights.total_dictations === 0) {
    body = <Message>{t("insights.empty")}</Message>;
  } else {
    const minutes = Math.round(insights.total_duration_seconds / 60);
    const time =
      minutes < 60
        ? t("insights.cards.minutes", { count: minutes })
        : t("insights.cards.hours", {
            hours: Math.floor(minutes / 60),
            minutes: minutes % 60,
          });
    body = (
      <>
        <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
          <StatCard
            label={t("insights.cards.totalWords")}
            value={formatCompact(insights.total_words, locale)}
          />
          <StatCard
            label={t("insights.cards.averageWpm")}
            value={Math.round(insights.average_wpm).toLocaleString(locale)}
            unit={t("insights.cards.wpmUnit")}
            hint={t("insights.hints.averageWpm")}
          />
          <StatCard
            label={t("insights.cards.wordsCleanedUp")}
            value={formatCompact(insights.words_cleaned_up, locale)}
            hint={t("insights.hints.wordsCleanedUp")}
          />
          <StatCard
            label={t("insights.cards.dictionaryWords")}
            value={formatCompact(insights.dictionary_words_used, locale)}
            hint={t("insights.hints.dictionaryWords")}
          />
          <StatCard
            label={t("insights.cards.dictations")}
            value={formatCompact(insights.total_dictations, locale)}
          />
          <StatCard label={t("insights.cards.timeDictating")} value={time} />
          <StatCard
            label={t("insights.cards.currentStreak")}
            value={t("insights.cards.days", {
              count: insights.current_streak_days,
            })}
          />
          <StatCard
            label={t("insights.cards.longestStreak")}
            value={t("insights.cards.days", {
              count: insights.longest_streak_days,
            })}
          />
        </div>
        <Heatmap insights={insights} />
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          <TopApps insights={insights} />
          <ActiveHours insights={insights} />
        </div>
      </>
    );
  }

  return (
    <div className="max-w-3xl w-full mx-auto flex flex-col gap-6 py-4">
      <header className="flex flex-col gap-1 px-1">
        <h1 className="text-2xl font-semibold tracking-tight">
          {t("insights.title")}
        </h1>
        <p className="text-sm text-mid-gray">{t("insights.subtitle")}</p>
      </header>
      {body}
    </div>
  );
};

const Message: React.FC<{ children: React.ReactNode }> = ({ children }) => (
  <div className="rounded-xl border border-dashed border-mid-gray/30 px-6 py-10 text-center text-sm text-mid-gray">
    {children}
  </div>
);
