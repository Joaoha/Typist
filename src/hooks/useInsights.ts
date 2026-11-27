import { useCallback, useEffect, useState } from "react";
import { commands, events, type InsightsSummary } from "@/bindings";

/** The user's current offset from UTC in minutes (e.g. 60 for UTC+1). */
export const localUtcOffsetMinutes = (): number =>
  -new Date().getTimezoneOffset();

interface UseInsightsResult {
  insights: InsightsSummary | null;
  loading: boolean;
  error: string | null;
  refresh: () => Promise<void>;
}

/**
 * Usage statistics computed by the backend from local history. Refreshes
 * whenever a dictation is added, re-transcribed or deleted.
 */
export const useInsights = (): UseInsightsResult => {
  const [insights, setInsights] = useState<InsightsSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const result = await commands.getInsights(localUtcOffsetMinutes());
      if (result.status === "ok") {
        setInsights(result.data);
        setError(null);
      } else {
        setError(result.error);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  useEffect(() => {
    const unlisten = events.historyUpdatePayload.listen((event) => {
      if (event.payload.action !== "toggled") {
        refresh();
      }
    });
    return () => {
      unlisten.then((fn) => fn());
    };
  }, [refresh]);

  return { insights, loading, error, refresh };
};
