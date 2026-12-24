import type { DayChange, Sprint } from "./api";
import { addDays, parseDay, toDay } from "./dates";

export type Unit = "points" | "items";

export interface BurndownDay {
  day: string;
  /** Work left at the end of the day; null for days still to come. */
  left: number | null;
  /** All work in the sprint at the end of the day, done or not. */
  scope: number | null;
  ideal: number;
}

/** Adds up a sprint's daily changes. The ideal line falls evenly from what the sprint held at
 *  the end of its first day to nothing at the end of its last. */
export function burndown(sprint: Pick<Sprint, "start" | "end">, changes: DayChange[], today: string, unit: Unit): BurndownDay[] {
  const upTo = (day: string) => {
    let scope = 0;
    let done = 0;
    for (const change of changes) {
      if (change.day > day) break;
      scope += change[unit];
      done += change[`done_${unit}`];
    }
    return { scope, left: scope - done };
  };
  const days: string[] = [];
  for (let day = sprint.start; day <= sprint.end; day = toDay(addDays(parseDay(day), 1))) days.push(day);
  const planned = upTo(sprint.start).scope;
  return days.map((day, i) => ({
    day,
    ...(day <= today ? upTo(day) : { scope: null, left: null }),
    ideal: days.length === 1 ? planned : planned * (1 - i / (days.length - 1)),
  }));
}

/** Round axis values from 0 to at least `max`. */
export function ticks(max: number, count = 4): number[] {
  const rough = Math.max(max, 1) / count;
  const size = 10 ** Math.floor(Math.log10(rough));
  const step = Math.max(1, [1, 2, 5, 10].map((n) => n * size).find((n) => n >= rough) ?? rough);
  return Array.from({ length: Math.ceil(Math.max(max, 1) / step) + 1 }, (_, i) => i * step);
}
