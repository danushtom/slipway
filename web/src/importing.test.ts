import { describe, expect, it } from "vitest";
import type { Member, StateDef } from "./api";
import { guess, parseCsv, prepare, readDate, readExport } from "./importing";

const states = [["todo", "To do", "todo"], ["doing", "In progress", "active"], ["done", "Done", "done"]].map(([id, name, category]) => ({ id, name, category }) as StateDef);
const members = [{ id: "m", name: "Maya Okafor", email: "maya@example.com" } as Member];

describe("CSV", () => {
  it("reads quotes, line breaks and semicolons", () => {
    expect(parseCsv('\uFEFFa,b\r\n"1, ""x""","two\nlines"\r\n\r\n3,')).toEqual([["a", "b"], ['1, "x"', "two\nlines"], ["3", ""]]);
    expect(parseCsv("a;b;c\n1,5;2;3")).toEqual([["a", "b", "c"], ["1,5", "2", "3"]]);
  });

  it("reads the dates that tools write", () => {
    const local = (...parts: [number, number, number, number, number]) => new Date(...parts).toISOString();
    expect(readDate("01/Mar/24 2:05 PM")).toBe(local(2024, 2, 1, 14, 5));
    expect(readDate("2024-03-01 10:00")).toBe(local(2024, 2, 1, 10, 0));
    expect(readDate("01/Xyz/24")).toBeNull();
    expect(readDate("")).toBeNull();
  });
});

describe("Jira", () => {
  const file = [
    "Summary,Issue key,Issue id,Issue Type,Status,Priority,Assignee,Parent,Sprint,Sprint,Labels,Labels,Custom field (Story Points),Created,Comment,Comment",
    'Pay by card,SHOP-2,102,Story,In Progress,High,maya@example.com,101,S1,S2,web,pay,3,01/Mar/24 2:05 PM,"01/Mar/24 3:00 PM;kim;Works; mostly","02/Mar/24 3:00 PM;lee;Good"',
    "Payments,SHOP-1,101,Epic,Waiting for customer,Medium,Someone Else,,,,,,,,,",
  ].join("\n");

  it("finds items, parents, comments and people", () => {
    const { tool, items } = readExport(file);
    expect(tool).toBe("jira");
    expect(items[0]).toMatchObject({ key: "SHOP-2", parent: "SHOP-1", sprint: "S2", tags: ["web", "pay"], points: 3 });
    expect(items[0]!.comments[0]).toMatchObject({ author: "kim", body: "Works; mostly" });
    const mapping = guess(items, { states, members }, []);
    expect(mapping).toEqual({ types: { Epic: "epic", Story: "story" }, states: { "In Progress": "doing", "Waiting for customer": "todo" }, people: { "maya@example.com": "m", "Someone Else": "" }, sprints: { S2: "" } });
  });

  it("sends parents first and notes what has no place here", () => {
    const data = readExport(file);
    const levels = prepare(data, guess(data.items, { states, members }, []), "todo");
    expect(levels.map((l) => l.map((i) => [i.source, i.under]))).toEqual([[["jira:SHOP-1", null]], [["jira:SHOP-2", "jira:SHOP-1"]]]);
    expect(levels[1]![0]!.body).toMatchObject({ priority: 2, assignee_id: "m", description: "Imported from Jira, where it was SHOP-2. It was in S2." });
    expect(levels[0]![0]!.body.description).toContain("assigned to Someone Else");
  });
});

it("reads the tree and the names of Azure DevOps", () => {
  const { tool, items } = readExport([
    "ID,Work Item Type,Title 1,Title 2,Assigned To,State,Tags,Iteration Path,Story Points",
    '7,Feature,Booking,,Maya Okafor <maya@example.com>,Active,"a; b",Shop\\Sprint 1,',
    "8,User Story,,Reserve,,New,,Shop,5",
    "9,Bug,Alone,,,Closed,,Shop,",
  ].join("\n"));
  expect(tool).toBe("azure");
  expect(items.map((i) => [i.title, i.parent, i.sprint])).toEqual([["Booking", "", "Sprint 1"], ["Reserve", "7", ""], ["Alone", "", ""]]);
  expect(guess(items, { states, members }, []).people).toEqual({ "Maya Okafor <maya@example.com>": "m" });
  expect(() => readExport("a,b\n1,2")).toThrow("not an export");
});
