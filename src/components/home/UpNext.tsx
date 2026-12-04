import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { commands, type AgentSystemCalendarEvent } from "@/bindings";
import { useAgentSystemStore } from "@/stores/agentSystemStore";

/** How far ahead to look, and how many events to list. */
const LOOKAHEAD_HOURS = 24;
const MAX_EVENTS = 3;

const formatStart = (start: string, locale: string): string | null => {
  const date = new Date(start);
  if (Number.isNaN(date.getTime())) return null;
  return new Intl.DateTimeFormat(locale, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "numeric",
    minute: "2-digit",
  }).format(date);
};

/**
 * "Up next": the next few events from the calendar connected in Agent
 * System. Renders nothing unless this device is connected, a calendar is
 * linked there and something is coming up.
 */
export const UpNext: React.FC = () => {
  const { t, i18n } = useTranslation();
  const paired = useAgentSystemStore((s) => s.status?.paired ?? false);
  const blocked = useAgentSystemStore(
    (s) => s.status?.blocked_by_policy ?? false,
  );
  const [events, setEvents] = useState<AgentSystemCalendarEvent[]>([]);

  useEffect(() => {
    if (!paired || blocked) {
      setEvents([]);
      return;
    }
    let cancelled = false;
    commands
      .agentSystemCalendarUpcoming(LOOKAHEAD_HOURS)
      .then((result) => {
        if (cancelled) return;
        setEvents(
          result.status === "ok" && result.data.connected
            ? result.data.events.slice(0, MAX_EVENTS)
            : [],
        );
      })
      .catch((error) => {
        // Optional extra: without it the page simply has no "Up next".
        console.warn("Failed to load upcoming events:", error);
      });
    return () => {
      cancelled = true;
    };
  }, [paired, blocked]);

  if (events.length === 0) return null;

  return (
    <section className="mt-9" data-testid="home-up-next">
      <h2 className="ty-eyebrow mb-2">{t("home.upNext")}</h2>
      {events.map((event) => {
        const when = formatStart(event.start, i18n.language);
        return (
          <div key={event.id} className="border-b border-line py-3">
            <div className="truncate font-medium">{event.title}</div>
            {when && <div className="text-[13px] text-muted">{when}</div>}
          </div>
        );
      })}
    </section>
  );
};
