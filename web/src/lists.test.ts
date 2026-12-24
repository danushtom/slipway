import { describe, expect, it } from "vitest";
import type { Filters, Item, Sprint } from "./api";
import { parseDay, sortSprints, toDay } from "./dates";
import { applyEdit, flatten, insertItem, matches, removeItem } from "./lists";
import type { ItemPages } from "./lists";
import { suggestKey, suggestSlug } from "./names";

const item = (number: number, points: number | null = null) => ({ number, points }) as Item;
const pages = (...groups: Item[][]): ItemPages => ({
  pageParams: groups.map(() => null),
  pages: groups.map((items, i) => ({
    items,
    next: i < groups.length - 1 ? "more" : null,
    ...(i === 0 && { total: groups.flat().length, points: 0 }),
  })),
});
const order = (data: ItemPages) => flatten(data).map((i) => i.number);

describe("moving items between loaded pages", () => {
  const data = pages([item(1, 2), item(2)], [item(3), item(4)]);

  it("removes an item and lowers the totals", () => {
    const next = removeItem(data, 1);
    expect(order(next)).toEqual([2, 3, 4]);
    expect(next.pages[0]).toMatchObject({ total: 3, points: -2 });
    expect(removeItem(data, 99)).toBe(data);
  });

  it("inserts before or after a neighbour on any page", () => {
    expect(order(insertItem(data, item(9), { before: 3 }))).toEqual([1, 2, 9, 3, 4]);
    expect(order(insertItem(data, item(9), { after: 4 }))).toEqual([1, 2, 3, 4, 9]);
    expect(insertItem(data, item(9, 5), { after: 4 }).pages[0]).toMatchObject({ total: 5, points: 5 });
  });

  it("puts an item last without a loaded neighbour, also in an empty list", () => {
    expect(order(insertItem(data, item(9), {}))).toEqual([1, 2, 3, 4, 9]);
    expect(order(insertItem(data, item(9), { before: 77 }))).toEqual([1, 2, 3, 4, 9]);
    expect(order(insertItem(pages([]), item(9), {}))).toEqual([9]);
  });

  it("shows an item that arrived on two pages once", () => {
    expect(order(pages([item(1), item(2)], [item(2), item(3)]))).toEqual([1, 2, 3]);
  });
});

describe("dates", () => {
  it("keeps a day the same in any time zone", () => {
    for (const day of ["2027-01-01", "2028-02-29", "2027-12-31"]) expect(toDay(parseDay(day))).toBe(day);
  });

  it("lists current sprints first and the latest ended one next", () => {
    const sprint = (name: string, start: string, end: string) => ({ name, start, end }) as Sprint;
    const sprints = [
      sprint("old", "2026-01-01", "2026-01-14"),
      sprint("last", "2026-02-01", "2026-02-14"),
      sprint("now", "2026-03-01", "2026-03-14"),
      sprint("next", "2026-03-15", "2026-03-28"),
    ];
    expect(sortSprints(sprints, "2026-03-14").map((s) => s.name)).toEqual(["now", "next", "last", "old"]);
  });
});

describe("showing an edit before the server replies", () => {
  const full = (number: number, fields: Partial<Item> = {}) =>
    ({ number, rank: number * 10, type: "task", title: `T${number}`, state: "todo", points: null, assignee_id: null, parent: null, sprint_id: null, tags: [], ...fields }) as Item;

  it("knows which lists an item belongs in", () => {
    const item = full(12, { title: "Fix the Map", state: "doing", assignee_id: "ada", parent: 3 });
    for (const filters of [{}, { state: "doing" }, { type: "bug,task" }, { assignee: "ada" }, { sprint: "none" }, { parent: "3" }, { q: "the map" }, { q: "WEB-12" }] as Filters[]) {
      expect(matches(item, filters), JSON.stringify(filters)).toBe(true);
    }
    for (const filters of [{ state: "todo" }, { type: "bug" }, { assignee: "none" }, { sprint: "s1" }, { parent: "none" }, { q: "maps" }, { q: "WEB-1" }] as Filters[]) {
      expect(matches(item, filters), JSON.stringify(filters)).toBe(false);
    }
  });

  it("updates an item in place and keeps its child count", () => {
    const data = pages([full(1, { child_count: 2 }), full(2)]);
    const next = applyEdit(data, full(1, { title: "New", points: 3 }), { state: "todo" });
    expect(flatten(next)[0]).toMatchObject({ title: "New", child_count: 2 });
    expect(next.pages[0]).toMatchObject({ total: 2, points: 3 });
  });

  it("moves an item out of one list and into another by rank", () => {
    const moved = full(2, { state: "done" });
    expect(order(applyEdit(pages([full(1), full(2), full(3)]), moved, { state: "todo" }))).toEqual([1, 3]);
    expect(order(applyEdit(pages([full(1), full(3)]), moved, { state: "done" }))).toEqual([1, 2, 3]);
  });

  it("only counts an item that belongs past the loaded pages", () => {
    const more = pages([full(1)], [full(2)]);
    more.pages[1]!.next = "more";
    const next = applyEdit(more, full(9), {});
    expect(order(next)).toEqual([1, 2]);
    expect(next.pages[0]?.total).toBe(3);
  });

  it("replaces a made-up number with the real one", () => {
    const next = applyEdit(pages([full(1), full(-5)]), full(2), {}, -5);
    expect(order(next)).toEqual([1, 2]);
    expect(next.pages[0]?.total).toBe(2);
  });
});

describe("suggested names", () => {
  it("makes project keys and web addresses the server accepts", () => {
    expect(suggestKey("Customer Portal")).toBe("CP");
    expect(suggestKey("2nd website")).toBe("NW");
    expect(suggestSlug("Café & Söhne Ltd.")).toBe("cafe-sohne-ltd");
    expect(suggestSlug("  --  ")).toBe("");
    expect(suggestSlug("a".repeat(39) + " b")).toMatch(/^[a-z0-9-]*[a-z0-9]$/);
  });
});
