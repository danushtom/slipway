import type { Sprint } from "./api";

/** Reads YYYY-MM-DD as a local date. `new Date(text)` would read it as UTC and shift it. */
export function parseDay(text: string) {
  const [year = 0, month = 1, day = 1] = text.split("-").map(Number);
  return new Date(year, month - 1, day);
}

export function toDay(date: Date) {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

export function addDays(date: Date, days: number) {
  const next = new Date(date);
  next.setDate(next.getDate() + days);
  return next;
}

export function sprintPhase(sprint: Sprint, today: string) {
  return today < sprint.start ? "Upcoming" : today > sprint.end ? "Ended" : "Active";
}

/** Current and coming sprints first, soonest first; then ended ones, latest first. */
export function sortSprints(sprints: Sprint[], today: string) {
  const ended = (s: Sprint) => sprintPhase(s, today) === "Ended";
  return sprints.toSorted((a, b) => {
    if (ended(a) !== ended(b)) return ended(a) ? 1 : -1;
    return ended(a) ? b.start.localeCompare(a.start) : a.start.localeCompare(b.start);
  });
}

const day = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });
const moment = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
export const formatDay = (text: string) => day.format(parseDay(text));
export const formatMoment = (iso: string) => moment.format(new Date(iso));

const ago = new Intl.RelativeTimeFormat(undefined, { numeric: "auto", style: "short" });

/** "5 min. ago", and the date once it is over a week old. */
export function formatAgo(iso: string, now = Date.now()) {
  const minutes = Math.round((new Date(iso).getTime() - now) / 60_000);
  if (minutes > -60) return ago.format(Math.min(0, minutes), "minute");
  if (minutes > -60 * 24) return ago.format(Math.round(minutes / 60), "hour");
  if (minutes > -60 * 24 * 7) return ago.format(Math.round(minutes / 60 / 24), "day");
  return day.format(new Date(iso));
}
