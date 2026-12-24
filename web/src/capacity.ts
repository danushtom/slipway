import type { Capacity, SprintResult, Sprint } from "./api";
import { addDays, parseDay, toDay } from "./dates";

/** The sprint's working days, as YYYY-MM-DD. */
export function workingDays(sprint: Pick<Sprint, "start" | "end">, workDays: number[]): string[] {
  const days: string[] = [];
  for (let day = parseDay(sprint.start); toDay(day) <= sprint.end; day = addDays(day, 1)) {
    // JavaScript counts Sunday as 0; here the week runs from Monday, 1, to Sunday, 7.
    if (workDays.includes(day.getDay() || 7)) days.push(toDay(day));
  }
  return days;
}

/** Points a person can get done on these days. */
export function capacityOf(person: Pick<Capacity, "per_day" | "days_off"> | undefined, days: string[]) {
  if (!person) return 0;
  return person.per_day * days.filter((day) => !person.days_off.includes(day)).length;
}

/** What a team usually finishes: the average of its last three ended sprints. */
export function averageVelocity(sprints: SprintResult[], today: string, unit: "points" | "items") {
  const ended = sprints.filter((s) => s.end < today).slice(-3);
  if (ended.length === 0) return null;
  return ended.reduce((sum, s) => sum + s[`done_${unit}`], 0) / ended.length;
}
