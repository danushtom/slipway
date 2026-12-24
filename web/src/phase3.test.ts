import { describe, expect, it } from "vitest";
import type { DayChange } from "./api";
import { burndown, ticks } from "./burndown";
import { affected } from "./live";
import { mentionAt, mentionedIn, splitMentions } from "./mentions";
import { formatSize } from "./sizes";

const change = (day: string, points: number, done_points = 0): DayChange => ({ day, points, done_points, items: 0, done_items: 0 });

describe("burndown", () => {
  const sprint = { start: "2027-01-04", end: "2027-01-08" };
  const changes = [change("2026-12-30", 6), change("2027-01-04", 2), change("2027-01-05", 0, 3), change("2027-01-06", 4, 1)];

  it("adds up what is left each day, and leaves coming days open", () => {
    const days = burndown(sprint, changes, "2027-01-06", "points");
    expect(days.map((d) => d.left)).toEqual([8, 5, 8, null, null]);
    expect(days.map((d) => d.scope)).toEqual([8, 8, 12, null, null]);
    expect(days.map((d) => d.ideal)).toEqual([8, 6, 4, 2, 0]);
  });

  it("copes with a one-day sprint, an empty one, and one that has ended", () => {
    expect(burndown({ start: "2027-01-04", end: "2027-01-04" }, changes, "2027-01-04", "points")).toEqual([{ day: "2027-01-04", left: 8, scope: 8, ideal: 8 }]);
    expect(burndown(sprint, [], "2027-01-04", "items")[0]).toMatchObject({ left: 0, ideal: 0 });
    // Work finished after the end does not change the chart.
    expect(burndown(sprint, [...changes, change("2027-01-20", 0, 8)], "2027-02-01", "points").at(-1)?.left).toBe(8);
  });

  it("picks round axis values that reach the top", () => {
    expect(ticks(8)).toEqual([0, 2, 4, 6, 8]);
    expect(ticks(0)).toEqual([0, 1]);
    expect(ticks(47)).toEqual([0, 20, 40, 60]);
    for (const max of [1, 3, 9, 13, 101, 999]) expect(ticks(max).at(-1)).toBeGreaterThanOrEqual(max);
  });
});

describe("mentions", () => {
  const people = [{ id: "1", name: "Ann" }, { id: "2", name: "Ann Lee" }, { id: "3", name: "Bo" }];

  it("finds each person once and prefers the longer name", () => {
    expect(mentionedIn("@Ann Lee and @Bo, @Bo!", people)).toEqual(["2", "3"]);
    expect(mentionedIn("mail bo@example.com or Ann", people)).toEqual([]);
    expect(splitMentions("Hi @Ann.", people).map((p) => p.text).join("")).toBe("Hi @Ann.");
  });

  it("knows when a name is being typed", () => {
    expect(mentionAt("Thanks @an", 10)).toBe("an");
    expect(mentionAt("@", 1)).toBe("");
    expect(mentionAt("me@home", 7)).toBeNull();
    expect(mentionAt("@Ann\nnext", 9)).toBeNull();
  });
});

describe("live notes", () => {
  it("refreshes only what a change can affect", () => {
    const keys = affected({ topic: "item", project: "acme/WEB", number: 4 });
    expect(keys).toContainEqual(["items", "acme/WEB"]);
    expect(keys).toContainEqual(["item", "acme/WEB", 4]);
    expect(keys.every((key) => key[1] === "acme/WEB")).toBe(true);
    expect(affected({ topic: "comment", project: null })).toEqual([]);
  });
});

it("writes sizes the way people read them", () => {
  expect([0, 840, 1536, 25 * 1024 ** 2, 20 * 1024 ** 3].map(formatSize)).toEqual(["0 B", "840 B", "1.5 KB", "25 MB", "20 GB"]);
});
