import { projectAt, request } from "./api";
import type { FieldDef, Kind, Member, Project, ProjectPath, Sprint, StateDef } from "./api";
import { dayReader, guessColumns, parseCsv, readDate, readNumber, readTable } from "./tables";
import type { Table, Target } from "./tables";

/** An item as Jira or Azure DevOps describes it, in its own words. */
export interface Foreign {
  source: string;
  key: string;
  type: string;
  title: string;
  description: string;
  state: string;
  priority: string;
  points: number | null;
  assignee: string;
  parent: string;
  sprint: string;
  tags: string[];
  created: string | null;
  comments: { author: string; at: string | null; body: string }[];
}

export interface Foreigners {
  tool: "jira" | "azure";
  items: Foreign[];
}

/** Turns the HTML that Azure DevOps keeps text in into plain text. */
export function plain(html: string) {
  if (!/<[a-z][^>]*>/i.test(html)) return html;
  const broken = html.replace(/<(br|\/p|\/div|\/li|\/h[1-6]|\/tr)[^>]*>/gi, "$&\n").replace(/<li[^>]*>/gi, "$&- ");
  // Parsed as a document of its own, in which nothing runs and nothing is fetched.
  return (new DOMParser().parseFromString(broken, "text/html").body.textContent ?? "").replace(/\n{3,}/g, "\n\n").trim();
}

/** Reads a file from Jira or Azure DevOps. Any other table gives null. */
export function readExport(text: string): Foreigners | null {
  const [head = [], ...rows] = parseCsv(text);
  const names = head.map((name) => name.trim().toLowerCase());
  const columns = (...wanted: string[]) => names.flatMap((name, i) => (wanted.includes(name) ? [i] : []));
  const reader = (...wanted: string[]) => {
    const found = columns(...wanted);
    return { all: (row: string[]) => found.map((i) => (row[i] ?? "").trim()).filter(Boolean), one: (row: string[]) => found.map((i) => (row[i] ?? "").trim()).find(Boolean) ?? "" };
  };

  if (names.includes("issue key") && names.includes("summary")) {
    const key = reader("issue key"), id = reader("issue id"), type = reader("issue type"), title = reader("summary"), description = reader("description");
    const state = reader("status"), priority = reader("priority"), assignee = reader("assignee"), created = reader("created"), sprint = reader("sprint"), labels = reader("labels");
    const parent = reader("parent key", "parent", "parent id", "custom field (epic link)", "epic link"), points = reader("custom field (story points)", "custom field (story point estimate)", "story points"), comment = reader("comment", "comments");
    // A parent can be named by its key or by an inner number.
    const keys = new Map(rows.map((row) => [id.one(row), key.one(row)]));
    const items = rows.filter((row) => key.one(row)).map((row): Foreign => ({
      source: `jira:${key.one(row)}`, key: key.one(row), type: type.one(row), title: title.one(row), description: description.one(row), state: state.one(row), priority: priority.one(row),
      points: readNumber(points.one(row)), assignee: assignee.one(row), parent: keys.get(parent.one(row)) ?? parent.one(row), sprint: sprint.all(row).at(-1) ?? "", tags: labels.all(row), created: readDate(created.one(row)),
      comments: comment.all(row).map((text_) => {
        const [at = "", author = "", ...body] = text_.split(";");
        // "date;author;text", unless somebody edited the file.
        return body.length && readDate(at) ? { at: readDate(at), author, body: body.join(";").trim() } : { at: null, author: "", body: text_ };
      }),
    }));
    return { tool: "jira", items };
  }
  if (names.includes("work item type") && names.includes("id")) {
    const id = reader("id"), type = reader("work item type"), description = reader("description", "repro steps"), state = reader("state"), priority = reader("priority");
    const assignee = reader("assigned to"), created = reader("created date"), sprint = reader("iteration path"), tags = reader("tags"), parent = reader("parent"), points = reader("story points", "effort", "size");
    // In a list that shows a tree, the title moves one column to the right for each level.
    const titles = names.flatMap((name, i) => (/^title( \d+)?$/.test(name) ? [i] : []));
    const above: string[] = [];
    const items = rows.filter((row) => id.one(row)).map((row): Foreign => {
      const level = Math.max(0, titles.findIndex((i) => (row[i] ?? "").trim() !== ""));
      above.length = level;
      const outer = above.findLast(Boolean) ?? "";
      above[level] = id.one(row);
      return {
        source: `azure:${id.one(row)}`, key: id.one(row), type: type.one(row), title: (row[titles[level] ?? -1] ?? "").trim(), description: plain(description.one(row)), state: state.one(row), priority: priority.one(row),
        points: readNumber(points.one(row)), assignee: assignee.one(row), parent: parent.one(row) || outer, sprint: sprint.one(row).split("\\").slice(1).join(" / "), tags: tags.one(row).split(";").map((t) => t.trim()).filter(Boolean), created: readDate(created.one(row)), comments: [],
      };
    });
    return { tool: "azure", items };
  }
  return null;
}

/** What each word in the file becomes here. */
export interface Mapping {
  types: Record<string, Kind>;
  states: Record<string, string>;
  /** Without an entry, or an empty one, an item stays unassigned or in the backlog. */
  people: Record<string, string>;
  sprints: Record<string, string>;
}

const letters = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

const guessKind = (type: string): Kind => {
  const name = type.toLowerCase();
  if (/epic|initiative/.test(name)) return "epic";
  if (/feature/.test(name)) return "feature";
  if (/bug|defect|incident/.test(name)) return "bug";
  if (/task|issue|to-?do/.test(name) && !/user/.test(name)) return "task";
  return "story";
};

const sameState = (name: string, states: StateDef[]) => states.find((s) => letters(s.name) === letters(name));

function guessState(name: string, states: StateDef[]) {
  const wanted = letters(name);
  const category = /done|closed|resolved|completed|removed|released|cancel|wont/.test(wanted) ? "done" : /progress|active|doing|review|test|commit|started|develop/.test(wanted) ? "active" : "todo";
  return (sameState(name, states) ?? states.find((s) => s.category === category) ?? states[0]!).id;
}

function guessPerson(name: string, members: Member[]) {
  // Azure DevOps and Slipway write "Name <email>".
  const [, shown = name, email = ""] = /^(.*?)\s*<([^>]+)>$/.exec(name) ?? [];
  const is = (value: string) => value.trim().toLowerCase();
  return (members.find((m) => [is(email), is(name)].includes(is(m.email))) ?? members.find((m) => is(m.name) === is(shown)))?.id ?? "";
}

const words = (values: string[]) => [...new Set(values.filter(Boolean))].sort((a, b) => a.localeCompare(b));

type Place = { states: StateDef[]; members: Member[] };

export function guess(items: Pick<Foreign, "type" | "state" | "assignee" | "sprint">[], { states, members }: Place, sprints: Sprint[]): Mapping {
  const map = <T>(values: string[], pick: (value: string) => T) => Object.fromEntries(words(values).map((value) => [value, pick(value)]));
  return {
    types: map(items.map((i) => i.type), guessKind),
    states: map(items.map((i) => i.state), (name) => guessState(name, states)),
    people: map(items.map((i) => i.assignee), (name) => guessPerson(name, members)),
    sprints: map(items.map((i) => i.sprint), (name) => sprints.find((s) => s.name.toLowerCase() === name.toLowerCase())?.id ?? ""),
  };
}

const KIND_NAMES = ["epic", "feature", "story", "bug", "task"];

/** Whether a word means just what it says here too, so nobody has to look at it. */
export function isPlain(name: keyof Mapping, word: string, { states, members }: Place, sprints: Sprint[]) {
  if (name === "types") return KIND_NAMES.includes(word.toLowerCase());
  if (name === "states") return sameState(word, states) !== undefined;
  if (name === "people") return guessPerson(word, members) !== "";
  return sprints.some((s) => s.name.toLowerCase() === word.toLowerCase());
}

const LEVEL: Record<Kind, number> = { epic: 0, feature: 1, story: 2, bug: 2, task: 3 };
/** Changes to items go last, so that they can go under new ones. */
const CHANGES = 4;

/** Priorities here go from 1 to 4. */
function priorityOf(name: string) {
  const word = name.toLowerCase();
  const number = /^p?(\d)\b/.exec(word);
  if (number) return Math.min(4, Math.max(1, Number(number[1])));
  if (/highest|blocker|critical|urgent/.test(word)) return 1;
  if (/high|major/.test(word)) return 2;
  return /low|minor|trivial/.test(word) ? 4 : 3;
}

/** An item to make or change, as it is sent. */
export interface Entry {
  label: string;
  title: string;
  /** Place in the list of the entry it belongs under. */
  under: number | null;
  wave: number;
  body: Record<string, unknown>;
  /** What is wrong with it, seen before it was sent. */
  problem?: string;
}

/** Items from another tool. What has no place here goes into the description. */
export function prepare({ tool, items }: Foreigners, mapping: Mapping, defaultState: string): Entry[] {
  const places = new Map(items.map((item, i) => [item.key, i]));
  const kindOf = (item: Foreign) => mapping.types[item.type] ?? "story";
  return items.map((item, i) => {
    const type = kindOf(item);
    const at = places.get(item.parent);
    const fits = at !== undefined && at !== i && LEVEL[kindOf(items[at]!)] < LEVEL[type];
    const notes = [`Imported from ${tool === "jira" ? "Jira" : "Azure DevOps"}, where it was ${item.key}.`];
    if (item.assignee && !mapping.people[item.assignee]) notes.push(`It was assigned to ${item.assignee}.`);
    if (item.sprint && !mapping.sprints[item.sprint]) notes.push(`It was in ${item.sprint}.`);
    if (item.parent && !fits) notes.push(`It belonged to ${item.parent}.`);
    const title = item.title.slice(0, 200) || item.key;
    return {
      label: item.key,
      title,
      under: fits ? at : null,
      wave: LEVEL[type],
      body: {
        source: item.source, type, title, description: `${item.description.slice(0, 19_000)}\n\n${notes.join(" ")}`.trim(),
        state: mapping.states[item.state] ?? defaultState, priority: priorityOf(item.priority), points: item.points !== null && item.points >= 0 && item.points <= 1000 ? item.points : null,
        assignee_id: mapping.people[item.assignee] || null, sprint_id: mapping.sprints[item.sprint] || null,
        tags: [...new Set(item.tags.map((t) => t.slice(0, 30)))].slice(0, 20), created_at: item.created, comments: item.comments.slice(-500),
      },
    };
  });
}

/** What the columns of any other table can hold. */
export function targetsOf(project: Pick<Project, "fields" | "role">): Target[] {
  return [
    { id: "title", label: "Title", names: ["summary", "name", "subject", "task", "task name", "item", "issue"] },
    { id: "key", label: "Key", names: ["id", "issue key", "number", "ticket", "ref", "reference", "issue id"] },
    { id: "type", label: "Type", names: ["issue type", "work item type", "kind", "category", "tracker"] },
    { id: "state", label: "State", names: ["status", "stage", "column", "list", "section/column"] },
    { id: "priority", label: "Priority", names: ["severity", "importance", "urgency"] },
    { id: "points", label: "Points", names: ["story points", "estimate", "effort", "size", "estimated points"] },
    { id: "assignee", label: "Assignee", names: ["assigned to", "assignees", "owner", "responsible", "assignee email", "assigned"] },
    { id: "sprint", label: "Sprint", names: ["iteration", "iteration path", "cycle", "milestone"] },
    { id: "parent", label: "Parent", names: ["parent key", "parent id", "parent task", "epic", "epic link", "parent issue", "belongs to", "under", "part of"] },
    { id: "tags", label: "Tags", names: ["labels", "label", "tag", "keywords"] },
    { id: "description", label: "Description", names: ["details", "body", "notes", "content", "text"] },
    ...(project.role === "admin" ? [{ id: "created", label: "Created", names: ["created at", "created date", "date created", "created on"] }] : []),
    ...project.fields.map((field) => ({ id: `field:${field.id}`, label: field.name, names: [`${field.name} own field`] })),
  ];
}

export interface OwnTable {
  table: Table;
  columns: (string | null)[];
  mapping: Mapping;
  /** For rows that don't say which type they are. */
  type: Kind;
}

function cellsOf(columns: (string | null)[]) {
  const at = new Map(columns.flatMap((id, i) => (id ? [[id, i] as const] : [])));
  return { has: (id: string) => at.has(id), read: (row: Table["rows"][number], id: string) => (row.cells[at.get(id) ?? -1] ?? "").trim() };
}

/** Finds the words in the mapped columns. Choices that were made for them stay. */
export function mapWords(table: Table, columns: (string | null)[], place: Place, sprints: Sprint[], before?: Mapping): Mapping {
  const { read } = cellsOf(columns);
  const fresh = guess(table.rows.map((row) => ({ type: read(row, "type"), state: read(row, "state"), assignee: read(row, "assignee"), sprint: read(row, "sprint") })), place, sprints);
  if (!before) return fresh;
  const keep = <T>(now: Record<string, T>, old: Record<string, T>) => Object.fromEntries(Object.entries(now).map(([word, value]) => [word, old[word] ?? value]));
  return { types: keep(fresh.types, before.types), states: keep(fresh.states, before.states), people: keep(fresh.people, before.people), sprints: keep(fresh.sprints, before.sprints) };
}

export function readOwn(text: string, project: Project, sprints: Sprint[]): OwnTable {
  const table = readTable(text);
  const columns = guessColumns(table.head, targetsOf(project));
  return { table, columns, mapping: mapWords(table, columns, project, sprints), type: "task" };
}

function ownValue(field: FieldDef, text: string, readDay: (text: string) => string | null): string | number | null {
  if (text === "") return null;
  if (field.kind === "text") return text;
  const value = field.kind === "number" ? readNumber(text) : field.kind === "date" ? readDay(text) : field.options.find((o) => o.name.toLowerCase() === text.toLowerCase())?.id;
  if (value === null || value === undefined) throw new Error(field.kind === "choice" ? `${field.name} has no option called ${text}.` : `${field.name} must be a ${field.kind}, not ${text}.`);
  return value;
}

/** Items from any table. A row with a key of this project changes that item. */
export function prepareOwn(own: OwnTable, project: Pick<Project, "key" | "fields">): Entry[] {
  const { table, mapping } = own;
  const { has, read } = cellsOf(own.columns);
  const numberIn = (key: string) => {
    const found = /^([a-z][a-z0-9]*)-(\d+)$/i.exec(key);
    return found?.[1]!.toUpperCase() === project.key ? Number(found[2]) : null;
  };
  // A row can name the one it belongs under by its key or by its title.
  const places = new Map<string, number>();
  table.rows.forEach((row, i) => { const title = read(row, "title").toLowerCase(); if (title && !places.has(title)) places.set(title, i); });
  table.rows.forEach((row, i) => { const key = read(row, "key").toLowerCase(); if (key) places.set(key, i); });
  const fields = project.fields.filter((f) => has(`field:${f.id}`)).map((field) => ({ field, readDay: dayReader(table.rows.map((row) => read(row, `field:${field.id}`))) }));
  const typeOf = (row: Table["rows"][number]) => mapping.types[read(row, "type")] ?? own.type;

  return table.rows.map((row, i): Entry => {
    const label = `Row ${row.line}`;
    const [title, key] = [read(row, "title"), read(row, "key")];
    const number = numberIn(key);
    const body: Record<string, unknown> = { label };
    let under: number | null = null;
    let problem: string | undefined;
    try {
      if (number !== null) body.number = number;
      else if (key) body.source = `csv:${key}`.slice(0, 200);
      if (title || number === null) body.title = title;
      if (!title && number === null) throw new Error("It has no title.");
      if (number === null || read(row, "type")) body.type = typeOf(row);
      const state = mapping.states[read(row, "state")];
      if (state) body.state = state;
      if (read(row, "priority")) body.priority = priorityOf(read(row, "priority"));
      if (has("points")) {
        const points = readNumber(read(row, "points"));
        if (points === null && read(row, "points")) throw new Error(`Points must be a number, not ${read(row, "points")}.`);
        body.points = points;
      }
      for (const [id, name, map] of [["assignee", "assignee_id", mapping.people], ["sprint", "sprint_id", mapping.sprints]] as const) {
        const word = read(row, id);
        // Somebody who is not known here says nothing about who has the item now.
        if (has(id) && (!word || map[word] || number === null)) body[name] = map[word] || null;
      }
      if (has("tags")) {
        const all = read(row, "tags");
        body.tags = all.split(all.includes(";") ? ";" : ",").map((tag) => tag.trim()).filter(Boolean);
      }
      if (has("description")) body.description = read(row, "description");
      if (number === null && has("created")) body.created_at = readDate(read(row, "created"));
      if (fields.length) body.fields = Object.fromEntries(fields.map(({ field, readDay }) => [field.id, ownValue(field, read(row, `field:${field.id}`), readDay)]));
      const parent = read(row, "parent");
      if (has("parent") && !parent) body.parent = null;
      if (parent) {
        const at = places.get(parent.toLowerCase());
        const known = numberIn(parent);
        if (known !== null) body.parent = known;
        else if (at === undefined || at === i) throw new Error(`It goes under ${parent}, which is not in this file.`);
        else if (numberIn(read(table.rows[at]!, "key")) !== null) body.parent = numberIn(read(table.rows[at]!, "key"));
        else {
          under = at;
          const [child, above] = [typeOf(row), typeOf(table.rows[at]!)];
          if (number === null && LEVEL[above] >= LEVEL[child]) throw new Error(`${child === "epic" ? "An" : "A"} ${child} can't go under ${above === "epic" ? "an" : "a"} ${above}.`);
        }
      }
    } catch (error) {
      problem = (error as Error).message;
    }
    return { label, title: title || key, under, wave: number === null ? LEVEL[typeOf(row)] : CHANGES, body, problem };
  });
}

export type Outcome = "created" | "changed" | "same" | "known" | "wrong";

/** What became of an entry, or would. */
export interface Fate {
  number: number | null;
  outcome: Outcome;
  changes: { field: string; from: string | null; to: string | null }[];
  problem?: string;
}

export interface Rules {
  /** Whether items that came in before are changed as well. */
  update_known: boolean;
}

const batchAt = (path: ProjectPath) => `${projectAt(path)}/items/batch`;
const wrong = (problem: string): Fate => ({ number: null, outcome: "wrong", changes: [], problem });

/** Asks the server what would happen to each entry. Nothing is changed by it. */
export async function check(path: ProjectPath, entries: Entry[], rules: Rules, onProgress: (done: number) => void): Promise<Fate[]> {
  const fates: Fate[] = entries.map((entry) => wrong(entry.problem ?? ""));
  const good = entries.flatMap((entry, i) => (entry.problem ? [] : [i]));
  let done = 0;
  const batches = Array.from({ length: Math.ceil(good.length / 100) }, (_, at) => good.slice(at * 100, at * 100 + 100));
  const work = async () => {
    for (let batch = batches.shift(); batch; batch = batches.shift()) {
      const answer = await request<Fate[]>("POST", batchAt(path), { ...rules, preview: true, quiet: true, items: batch.map((i) => entries[i]!.body) });
      batch.forEach((i, at) => { fates[i] = answer[at]!; });
      done += batch.length;
      onProgress(done);
    }
  };
  await Promise.all([work(), work(), work()]);
  // What goes under something that can't come in can't either.
  for (let found = true; found;) {
    found = false;
    entries.forEach((entry, i) => {
      if (entry.under === null || fates[i]!.outcome === "wrong" || fates[entry.under]!.outcome !== "wrong") return;
      fates[i] = wrong(`It goes under ${entries[entry.under]!.label}, which has a problem.`);
      found = true;
    });
  }
  return fates;
}

/** Sends everything that has no problem, in batches, parents first. `numbers` remembers what
 *  is done, so after a failure it can go on from there. */
export async function send(path: ProjectPath, entries: Entry[], fates: Fate[], rules: Rules, numbers: Map<number, number>, onProgress: () => void) {
  const due = entries.flatMap((_, i) => (["created", "changed"].includes(fates[i]!.outcome) ? [i] : []));
  fates.forEach((fate, i) => { if (fate.number !== null) numbers.set(i, fate.number); });
  const sent = new Set([...numbers.keys()].filter((i) => fates[i]!.outcome === "created"));
  for (let wave = 0; wave <= CHANGES; wave++) {
    const now = due.filter((i) => entries[i]!.wave === wave && !sent.has(i));
    for (let at = 0; at < now.length; at += 50) {
      const batch = now.slice(at, at + 50);
      const items = batch.map((i) => {
        const { under, body } = entries[i]!;
        return under === null ? body : { ...body, parent: numbers.get(under) ?? null };
      });
      const answer = await request<Fate[]>("POST", batchAt(path), { ...rules, quiet: true, items });
      batch.forEach((i, n) => numbers.set(i, answer[n]!.number!));
      onProgress();
    }
  }
}
