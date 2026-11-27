import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { convertFileSrc } from "@tauri-apps/api/core";
import { readFile } from "@tauri-apps/plugin-fs";
import { Mic, Search, X } from "lucide-react";
import { toast } from "sonner";
import {
  commands,
  events,
  type HistoryEntry,
  type HistoryUpdatePayload,
} from "@/bindings";
import { useOsType } from "@/hooks/useOsType";
import { useInsights } from "@/hooks/useInsights";
import { useSettings } from "@/hooks/useSettings";
import { useNavigation } from "../shell/NavigationContext";
import { Page } from "../shell/Page";
import { Button } from "../ui/Button";
import { UpNext } from "./UpNext";
import { FeedEntry } from "./FeedEntry";
import { StatsStrip } from "./StatsStrip";
import { describeDay, groupByDay } from "./feedFormat";

const PAGE_SIZE = 30;
const SEARCH_DEBOUNCE_MS = 250;

const greetingKey = (hour: number): string => {
  if (hour < 12) return "home.greeting.morning";
  if (hour < 18) return "home.greeting.afternoon";
  return "home.greeting.evening";
};

export const HomeView: React.FC = () => {
  const { t, i18n } = useTranslation();
  const navigation = useNavigation();
  const onOpenInsights = navigation
    ? () => navigation.navigate("insights")
    : undefined;
  const osType = useOsType();
  const { insights } = useInsights();
  const { settings } = useSettings();

  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const [loading, setLoading] = useState(true);
  const [hasMore, setHasMore] = useState(false);
  const [query, setQuery] = useState("");
  const [activeQuery, setActiveQuery] = useState("");
  const [startingMeeting, setStartingMeeting] = useState(false);

  const sentinelRef = useRef<HTMLDivElement>(null);
  const entriesRef = useRef<HistoryEntry[]>([]);
  const loadingRef = useRef(false);
  const requestRef = useRef(0);

  useEffect(() => {
    entriesRef.current = entries;
  }, [entries]);

  // Debounce typing into the query that is actually searched.
  useEffect(() => {
    const handle = setTimeout(
      () => setActiveQuery(query.trim()),
      SEARCH_DEBOUNCE_MS,
    );
    return () => clearTimeout(handle);
  }, [query]);

  const loadPage = useCallback(
    async (cursor?: number) => {
      const isFirstPage = cursor === undefined;
      if (!isFirstPage && loadingRef.current) return;
      loadingRef.current = true;
      const request = ++requestRef.current;
      if (isFirstPage) setLoading(true);
      try {
        const result = activeQuery
          ? await commands.searchHistoryEntries(
              activeQuery,
              cursor ?? null,
              PAGE_SIZE,
            )
          : await commands.getHistoryEntries(cursor ?? null, PAGE_SIZE);
        // A newer search superseded this one.
        if (request !== requestRef.current) return;
        if (result.status === "ok") {
          const { entries: page, has_more } = result.data;
          setEntries((prev) => (isFirstPage ? page : [...prev, ...page]));
          setHasMore(has_more);
        }
      } catch (error) {
        console.error("Failed to load dictations:", error);
      } finally {
        if (request === requestRef.current) {
          setLoading(false);
          loadingRef.current = false;
        }
      }
    },
    [activeQuery],
  );

  useEffect(() => {
    loadPage();
  }, [loadPage]);

  // Infinite scroll. Depends on entries.length so the observer is re-created
  // after each page: a sentinel still on screen (short pages, tall window)
  // fires again and keeps loading.
  useEffect(() => {
    if (loading || !hasMore) return;
    const sentinel = sentinelRef.current;
    if (!sentinel) return;
    const observer = new IntersectionObserver(
      (observed) => {
        if (observed[0]?.isIntersecting) {
          const last = entriesRef.current[entriesRef.current.length - 1];
          if (last) loadPage(last.id);
        }
      },
      { threshold: 0 },
    );
    observer.observe(sentinel);
    return () => observer.disconnect();
  }, [loading, hasMore, loadPage, entries.length]);

  // Live updates from the transcription pipeline.
  useEffect(() => {
    const unlisten = events.historyUpdatePayload.listen((event) => {
      const payload: HistoryUpdatePayload = event.payload;
      if (payload.action === "added") {
        // New dictations only join an unfiltered feed.
        if (!activeQuery) {
          setEntries((prev) => [payload.entry, ...prev]);
        }
      } else if (payload.action === "updated") {
        setEntries((prev) =>
          prev.map((e) => (e.id === payload.entry.id ? payload.entry : e)),
        );
      } else if (payload.action === "deleted") {
        setEntries((prev) => prev.filter((e) => e.id !== payload.id));
      }
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [activeQuery]);

  const copyText = useCallback(
    async (text: string) => {
      try {
        await navigator.clipboard.writeText(text);
        return true;
      } catch (error) {
        console.error("Failed to copy:", error);
        toast.error(t("home.feed.copyError"));
        return false;
      }
    },
    [t],
  );

  const retry = useCallback(
    async (id: number) => {
      try {
        const result = await commands.retryHistoryEntryTranscription(id);
        if (result.status !== "ok") throw new Error(String(result.error));
      } catch (error) {
        console.error("Failed to re-transcribe:", error);
        toast.error(t("home.feed.retryError"));
      }
    },
    [t],
  );

  const toggleSaved = useCallback(async (id: number) => {
    const flip = () =>
      setEntries((prev) =>
        prev.map((e) => (e.id === id ? { ...e, saved: !e.saved } : e)),
      );
    flip();
    try {
      const result = await commands.toggleHistoryEntrySaved(id);
      if (result.status !== "ok") flip();
    } catch (error) {
      console.error("Failed to toggle saved:", error);
      flip();
    }
  }, []);

  const deleteEntry = useCallback(
    async (id: number) => {
      const previous = entriesRef.current;
      setEntries((prev) => prev.filter((e) => e.id !== id));
      try {
        const result = await commands.deleteHistoryEntry(id);
        if (result.status !== "ok") throw new Error(String(result.error));
      } catch (error) {
        console.error("Failed to delete dictation:", error);
        toast.error(t("home.feed.deleteError"));
        setEntries(previous);
      }
    },
    [t],
  );

  const getAudioUrl = useCallback(
    async (fileName: string) => {
      try {
        const result = await commands.getAudioFilePath(fileName);
        if (result.status !== "ok") return null;
        if (osType === "linux") {
          const data = await readFile(result.data);
          return URL.createObjectURL(new Blob([data], { type: "audio/wav" }));
        }
        return convertFileSrc(result.data, "asset");
      } catch (error) {
        console.error("Failed to load recording:", error);
        return null;
      }
    },
    [osType],
  );

  // Start a meeting recording the way the Meetings page does by default
  // (with system audio where the platform supports it), then show it there.
  const recordMeeting = useCallback(async () => {
    setStartingMeeting(true);
    try {
      const status = await commands.getMeetingStatus();
      if (status.state === "idle") {
        const systemAudio = await commands.isSystemAudioCaptureSupported();
        const result = await commands.startMeeting(systemAudio);
        if (result.status === "error") {
          toast.error(
            t("settings.meetings.recorder.startError", { error: result.error }),
          );
          return;
        }
      }
      navigation?.navigate("meetings");
    } catch (error) {
      console.error("Failed to start meeting:", error);
      toast.error(
        t("settings.meetings.recorder.startError", { error: String(error) }),
      );
    } finally {
      setStartingMeeting(false);
    }
  }, [navigation, t]);

  const groups = groupByDay(entries);

  // When retention has trimmed history, say so: the feed is shorter than the
  // usage Insights reports, which would otherwise look like lost data.
  const retention = settings?.recording_retention_period ?? "preserve_limit";
  const historyLimit = settings?.history_limit ?? 0;
  const isCapped =
    retention !== "never" &&
    !activeQuery &&
    !hasMore &&
    !loading &&
    entries.length > 0 &&
    (insights?.total_dictations ?? 0) > entries.length;
  const retentionNote = isCapped ? (
    <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-[13px] text-muted">
      <span>
        {retention === "preserve_limit"
          ? t("home.feed.retentionLimit", { count: historyLimit })
          : t("home.feed.retentionPeriod")}{" "}
        {t("home.feed.retentionInsights")}
      </span>
      {navigation && (
        <button
          type="button"
          onClick={() => navigation.navigate("advanced")}
          className="font-medium text-ink hover:underline cursor-pointer"
        >
          {t("home.feed.retentionAction")}
        </button>
      )}
    </div>
  ) : null;

  let feed: React.ReactNode;
  if (loading && entries.length === 0) {
    feed = <FeedMessage>{t("home.feed.loading")}</FeedMessage>;
  } else if (entries.length === 0) {
    feed = (
      <FeedMessage>
        {activeQuery
          ? t("home.feed.noResults", { query: activeQuery })
          : t("home.feed.empty")}
      </FeedMessage>
    );
  } else {
    feed = (
      <div className="flex flex-col gap-9">
        {groups.map((group) => {
          const day = describeDay(group.key, i18n.language);
          const label =
            day.kind === "today"
              ? t("home.feed.today")
              : day.kind === "yesterday"
                ? t("home.feed.yesterday")
                : day.label;
          return (
            <section key={group.key}>
              <h2 className="ty-eyebrow mb-2">{label}</h2>
              {group.entries.map((entry) => (
                <FeedEntry
                  key={entry.id}
                  entry={entry}
                  onCopy={copyText}
                  onRetry={retry}
                  onToggleSaved={toggleSaved}
                  onDelete={deleteEntry}
                  getAudioUrl={getAudioUrl}
                />
              ))}
            </section>
          );
        })}
        <div ref={sentinelRef} className="h-1" />
        {retentionNote}
      </div>
    );
  }

  return (
    <Page
      title={t(greetingKey(new Date().getHours()))}
      sub={t("home.subtitle")}
      actions={
        <>
          <div className="relative w-56">
            <Search
              size={14}
              className="absolute start-3 top-1/2 -translate-y-1/2 text-muted pointer-events-none"
            />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("home.feed.searchPlaceholder")}
              aria-label={t("home.feed.searchPlaceholder")}
              className="h-[34px] w-full rounded-[9px] border border-line bg-surface ps-8 pe-8 text-sm text-ink placeholder:text-muted hover:border-ink/30 focus:border-accent-ink focus:outline-none transition-colors [&::-webkit-search-cancel-button]:hidden"
            />
            {query && (
              <button
                type="button"
                onClick={() => setQuery("")}
                title={t("home.feed.clearSearch")}
                aria-label={t("home.feed.clearSearch")}
                className="absolute end-2.5 top-1/2 -translate-y-1/2 text-muted hover:text-ink cursor-pointer"
              >
                <X size={14} />
              </button>
            )}
          </div>
          <Button
            variant="primary"
            onClick={recordMeeting}
            disabled={startingMeeting}
            data-testid="home-record-meeting"
          >
            <Mic size={15} />
            {t("home.recordMeeting")}
          </Button>
        </>
      }
    >
      <StatsStrip insights={insights} onOpenInsights={onOpenInsights} />
      <UpNext />
      <div className="mt-9">{feed}</div>
    </Page>
  );
};

const FeedMessage: React.FC<{ children: React.ReactNode }> = ({ children }) => (
  <p className="py-6 text-muted">{children}</p>
);
