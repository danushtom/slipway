import { describe, expect, it } from "vitest";
import type { FieldDef, Member, Project, Sprint, StateDef } from "./api";
import { guess, isPlain, prepare, prepareOwn, readExport, readOwn } from "./importing";
import { pageAt, pagesFrom } from "./pageFiles";
import { csvLine, dayReader, guessColumns, parseCsv, readDate, readNumber, readTable } from "./tables";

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
    const { tool, items } = readExport(file)!;
    expect(tool).toBe("jira");
    expect(items[0]).toMatchObject({ key: "SHOP-2", parent: "SHOP-1", sprint: "S2", tags: ["web", "pay"], points: 3 });
    expect(items[0]!.comments[0]).toMatchObject({ author: "kim", body: "Works; mostly" });
    const mapping = guess(items, { states, members }, []);
    expect(mapping).toEqual({ types: { Epic: "epic", Story: "story" }, states: { "In Progress": "doing", "Waiting for customer": "todo" }, people: { "maya@example.com": "m", "Someone Else": "" }, sprints: { S2: "" } });
  });

  it("sends parents first and notes what has no place here", () => {
    const data = readExport(file)!;
    const entries = prepare(data, guess(data.items, { states, members }, []), "todo");
    expect(entries.map((e) => [e.body.source, e.under, e.wave])).toEqual([["jira:SHOP-2", 1, 2], ["jira:SHOP-1", null, 0]]);
    expect(entries[0]!.body).toMatchObject({ priority: 2, assignee_id: "m", description: "Imported from Jira, where it was SHOP-2. It was in S2." });
    expect(entries[1]!.body.description).toContain("assigned to Someone Else");
  });
});

it("reads the tree and the names of Azure DevOps", () => {
  const { tool, items } = readExport([
    "ID,Work Item Type,Title 1,Title 2,Assigned To,State,Tags,Iteration Path,Story Points",
    '7,Feature,Booking,,Maya Okafor <maya@example.com>,Active,"a; b",Shop\\Sprint 1,',
    "8,User Story,,Reserve,,New,,Shop,5",
    "9,Bug,Alone,,,Closed,,Shop,",
  ].join("\n"))!;
  expect(tool).toBe("azure");
  expect(items.map((i) => [i.title, i.parent, i.sprint])).toEqual([["Booking", "", "Sprint 1"], ["Reserve", "7", ""], ["Alone", "", ""]]);
  expect(guess(items, { states, members }, []).people).toEqual({ "Maya Okafor <maya@example.com>": "m" });
  expect(readExport("a,b\n1,2")).toBeNull();
});

describe("any other table", () => {
  const field = (id: string, name: string, kind: FieldDef["kind"], options: FieldDef["options"] = []) => ({ id, name, kind, options, types: [], on_card: false }) as FieldDef;
  const project = { key: "WEB", role: "admin", states, members, fields: [field("f1", "Customer", "text"), field("f2", "Due", "date"), field("f3", "Size", "choice", [{ id: "l", name: "Large" }])] } as unknown as Project;
  const sprints = [{ id: "s1", name: "Sprint 1" }] as Sprint[];

  it("finds out what the columns hold", () => {
    const targets = [{ id: "title", label: "Title", names: ["summary"] }, { id: "state", label: "State", names: ["status"] }, { id: "key", label: "Key", names: ["id"] }];
    expect(guessColumns(["Summary", "STATUS", "Title", "id", "", "Other"], targets)).toEqual([null, "state", "title", "key", null, null]);
    expect(guessColumns(["Status (current)"], targets)).toEqual(["state"]);
  });

  it("makes new items, and changes those with a key of this project", () => {
    const own = readOwn([
      "Key,Title,Type,Status,Points,Assignee,Sprint,Parent,Tags,Customer,Due,Size",
      'WEB-4,,,,,,,,,,,',
      'WEB-5,Renamed,Bug,Done,"2,5",Kim,sprint 1,web-4,a; b,Acme,3/4/2026,large',
      "T-1,Pay,Epic,To do,,maya okafor,,,,,25/4/2026,",
      "T-2,By card,Story,In progress,3,,,T-1,x,,,",
      ",Form,Task,,,,,By card,,,,",
    ].join("\n"), project, sprints);
    expect(own.columns).toEqual(["key", "title", "type", "state", "points", "assignee", "sprint", "parent", "tags", "field:f1", "field:f2", "field:f3"]);
    const [first, second, third, fourth, fifth] = prepareOwn(own, project);
    // Empty cells empty what they are about, but nothing can be without a title or a state.
    expect(first).toMatchObject({ label: "Row 2", wave: 4, body: { number: 4, points: null, assignee_id: null, parent: null, tags: [], fields: { f1: null } } });
    for (const name of ["title", "type", "state", "priority", "description", "created_at"]) expect(first!.body).not.toHaveProperty(name);
    // Kim is not known here, which says nothing about who has the item.
    expect(second!.body).not.toHaveProperty("assignee_id");
    expect(second!.body).toMatchObject({ number: 5, title: "Renamed", type: "bug", state: "done", points: 2.5, sprint_id: "s1", parent: 4, tags: ["a", "b"], fields: { f1: "Acme", f2: "2026-04-03", f3: "l" } });
    expect(third).toMatchObject({ under: null, wave: 0, body: { source: "csv:T-1", assignee_id: "m", type: "epic" } });
    expect([fourth!.under, fifth!.under]).toEqual([2, 3]);
    expect(fifth!.body).not.toHaveProperty("source");
  });

  it("says what is wrong with a row", () => {
    const problems = (...rows: string[]) => prepareOwn(readOwn(["Title,Type,Points,Parent,Size,Due", ...rows].join("\n"), project, sprints), project).map((e) => e.problem);
    expect(problems(",Task,,,,", "A,Task,many,,,", "B,Task,,Nowhere,,", "C,Epic,,D,,", "D,Task,,,Tiny,", "E,Task,,,,31/2/2026", "F,Task,,WEB-1,,")).toEqual([
      "It has no title.", "Points must be a number, not many.", "It goes under Nowhere, which is not in this file.", "A epic can't go under a task.".replace("A epic", "An epic"),
      "Size has no option called Tiny.", "Due must be a date, not 31/2/2026.", undefined,
    ]);
  });

  it("knows which words need no thought", () => {
    expect(isPlain("states", "in progress", project, sprints)).toBe(true);
    expect(isPlain("states", "Doing", project, sprints)).toBe(false);
    expect(isPlain("types", "Epic", project, sprints)).toBe(true);
    expect(isPlain("people", "Maya Okafor <maya@example.com>", project, sprints)).toBe(true);
  });

  it("reads days and numbers the way they are written", () => {
    expect(["3/4/2026", "25/4/2026"].map(dayReader(["3/4/2026", "25/4/2026"]))).toEqual(["2026-04-03", "2026-04-25"]);
    expect(["3/4/2026", "4/25/2026"].map(dayReader(["3/4/2026", "4/25/2026"]))).toEqual(["2026-03-04", "2026-04-25"]);
    expect(["2026-1-5", "5 Jan 2026", "soon"].map(dayReader([]))).toEqual(["2026-01-05", "2026-01-05", null]);
    expect(["2.5", "2,5", "-1", "1,000.5", ""].map(readNumber)).toEqual([2.5, 2.5, -1, null, null]);
  });

  it("keeps the lines of the file and undoes what made cells safe", () => {
    const { head, rows } = readTable("A,B\n\n'=1,'quoted'\n,\n\"two\nlines\",-5");
    expect([head, rows]).toEqual([["A", "B"], [{ line: 3, cells: ["=1", "'quoted'"] }, { line: 5, cells: ["two\nlines", "-5"] }]]);
    expect(csvLine(["=1", 'a"b', "x;y", "-5", "ok"])).toBe("'=1,\"a\"\"b\",\"x;y\",-5,ok\r\n");
    expect(() => readTable("A,B\n")).toThrow("nothing in this file");
  });
});

describe("Markdown files", () => {
  it("become a tree of pages", () => {
    const pages = pagesFrom([
      { path: "Guide/Steps.md", text: "1. Go" }, { path: "Guide.md", text: '---\ntitle: "How/to"\n---\n\nHi\n' }, { path: "Notes/README.md", text: "All notes" }, { path: "Notes/Old/One.md", text: "1" }, { path: "README.md", text: "Top" },
    ]);
    expect(pages.map((p) => [...p.above, p.title].join(" > "))).toEqual(["How/to", "Notes", "README", "How/to > Steps", "Notes > Old", "Notes > Old > One"]);
    expect(pages.map((p) => p.body)).toEqual(["Hi", "All notes", "Top", "1. Go", "", "1"]);
  });

  it("find the page they belong to", () => {
    const pages = [{ id: "a", title: "Guide", parent: null }, { id: "b", title: "Steps", parent: "a" }, { id: "c", title: "Guide", parent: "b" }];
    expect(pageAt(pages, null, ["guide", "Steps"])?.id).toBe("b");
    expect(pageAt(pages, "b", ["Guide"])?.id).toBe("c");
    expect(pageAt(pages, null, ["Steps"])).toBeNull();
  });
});
