// Time words for sessions, and a clock that ticks for countdowns.
import { useEffect, useState } from "react";

import type { SessionLength, SessionView } from "./api";

/** Re-renders every `ms` so "time left" stays current. */
export function useNow(ms = 15_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(t);
  }, [ms]);
  return now;
}

export const hhmm = (ms: number): string =>
  new Date(ms).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

/** "1 h 12 min left", "47 min left", "Less than a minute left". */
export function timeLeft(s: SessionView, now: number): string {
  const mins = Math.max(0, Math.ceil((s.ends_at_ms - now) / 60_000));
  if (mins < 1) return "Less than a minute left";
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return `${h ? `${h} h ` : ""}${h && !m ? "" : `${m} min `}left`.replace("  ", " ");
}

/** How far through the session we are, 0 to 1. */
export function progress(s: SessionView, now: number): number {
  const total = s.ends_at_ms - s.started_at_ms;
  return total > 0 ? Math.min(1, Math.max(0, (now - s.started_at_ms) / total)) : 1;
}

/** Fraction of the session still to go, for the bar (it shrinks). */
export const remaining = (s: SessionView, now: number): number => 1 - progress(s, now);

/** "Until 18:00" can't start at or after 18:00 local time. */
export function pastSix(now: number): boolean {
  const d = new Date(now);
  return d.getHours() >= 18;
}

export const LENGTH_PHRASE: Record<SessionLength, string> = {
  "30m": "30 minutes",
  "1h": "1 hour",
  "4h": "4 hours",
  until_18: "until 18:00",
};
