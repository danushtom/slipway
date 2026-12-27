import { describe, expect, it } from "vitest";
import type { DayChange, FieldDef, Item, SprintResult, StateDef } from "./api";
import { burndown, ticks } from "./burndown";
import { averageVelocity, capacityOf, workingDays } from "./capacity";
import { withChanges } from "./lists";
import { affected } from "./live";
import { mentionAt, mentionedIn, splitMentions } from "./mentions";
import { fromLink, queriesWith, NOT_FINISHED, columnsOf, runnable, sortsOf } from "./queries";
import { formatSize } from "./sizes";
import { canMove } from "./states";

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
    expect(keys).toContainEqual(["overview", "acme"]);
    expect(keys.every((key) => key[1] === "acme/WEB" || key[0] === "overview")).toBe(true);
    expect(affected({ topic: "comment", project: null })).toEqual([]);
    expect(affected({ topic: "from the future" as "item", project: "acme/WEB" })).toEqual([]);
  });
});

it("reads links out of charts, and nothing else", () => {
  const link = queriesWith("assignee", null);
  const read = fromLink(new URLSearchParams(link.split("?")[1]).get("where"));
  expect(read?.conditions).toEqual([{ field: "category", test: "is_not", values: ["done"] }, { field: "assignee", test: "is", values: [null] }]);
  expect([null, "", "{", "{}", '{"match":"all","conditions":[{"field":1}]}', '{"match":"none","conditions":[]}'].map(fromLink)).toEqual(Array(6).fill(null));
});

it("writes sizes the way people read them", () => {
  expect([0, 840, 1536, 25 * 1024 ** 2, 20 * 1024 ** 3].map(formatSize)).toEqual(["0 B", "840 B", "1.5 KB", "25 MB", "20 GB"]);
});

describe("planning", () => {
  it("counts working days, and days off only when they are working days", () => {
    // Monday 4 to Sunday 17 January 2027.
    const days = workingDays({ start: "2027-01-04", end: "2027-01-17" }, [1, 2, 3, 4, 5]);
    expect(days).toHaveLength(10);
    expect(days.at(-1)).toBe("2027-01-15");
    expect(workingDays({ start: "2027-01-04", end: "2027-01-10" }, [7])).toEqual(["2027-01-10"]);
    expect(capacityOf({ per_day: 1.5, days_off: ["2027-01-05", "2027-01-09"] }, days)).toBe(13.5);
    expect(capacityOf(undefined, days)).toBe(0);
  });

  it("averages the last three sprints that have ended", () => {
    const sprint = (end: string, done_points: number) => ({ end, done_points }) as SprintResult;
    const sprints = [sprint("2027-01-01", 100), sprint("2027-01-10", 6), sprint("2027-01-20", 9), sprint("2027-01-30", 12), sprint("2027-02-10", 1)];
    expect(averageVelocity(sprints, "2027-02-05", "points")).toBe(9);
    expect(averageVelocity(sprints, "2026-01-01", "points")).toBeNull();
  });
});

describe("workflows and fields", () => {
  const states = [{ id: "a", next: ["b"] }, { id: "b", next: [] }, { id: "c", next: [] }] as unknown as StateDef[];

  it("allows only the moves a workflow has", () => {
    expect([canMove(states, "a", "b"), canMove(states, "a", "c"), canMove(states, "a", "a"), canMove(states, "b", "c")]).toEqual([true, false, true, true]);
    // An item in a state that is gone must not be stuck.
    expect(canMove(states, "gone", "c")).toBe(true);
  });

  it("changes only the fields an edit names", () => {
    const item = { title: "T", fields: { a: 1, b: "x" } } as unknown as Item;
    expect(withChanges(item, { fields: { b: null, c: "y" } })).toEqual({ title: "T", fields: { a: 1, c: "y" } });
    expect(withChanges(item, { title: "U" })).toEqual({ title: "U", fields: { a: 1, b: "x" } });
  });

  it("leaves out conditions that are unfinished or about removed fields", () => {
    const project = { fields: [{ id: "f1", name: "Cost", kind: "number" }] as unknown as FieldDef[] };
    const definition = {
      match: "all" as const, sort: { field: "field:gone", descending: true },
      conditions: [
        { field: "title", test: "contains" as const, values: [""] }, { field: "points", test: "empty" as const, values: [] },
        { field: "field:f1", test: "min" as const, values: [0] }, { field: "field:gone", test: "is" as const, values: [1] }, { field: "assignee", test: "is" as const, values: [null] },
      ],
    };
    const ready = runnable(definition, project);
    expect(ready.conditions.map((c) => c.field)).toEqual(["points", "field:f1", "assignee"]);
    expect(ready.sort).toBeNull();
    expect(runnable(NOT_FINISHED, project)).toEqual(NOT_FINISHED);
    expect(columnsOf(project).at(-1)).toEqual({ id: "field:f1", label: "Cost", type: "number" });
    expect(sortsOf(project).map((s) => s.id)).toContain("field:f1");
  });
});
