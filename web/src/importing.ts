import { projectAt, request } from "./api";
import type { Kind, Member, ProjectPath, Sprint, StateDef } from "./api";

/** Reads comma-separated values, as spreadsheets and other tools write them. */
export function parseCsv(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  const source = text.replace(/^\uFEFF/, "");
  // Some versions of Excel write semicolons instead.
  const first = source.slice(0, source.search(/\r|\n|$/));
  const comma = first.split(";").length > first.split(",").length ? ";" : ",";
  for (let i = 0; i < source.length; i++) {
    const c = source[i]!;
    if (quoted) {
      if (c !== '"') cell += c;
      else if (source[i + 1] === '"') { cell += '"'; i++; }
      else quoted = false;
    } else if (c === '"' && cell === "") quoted = true;
    else if (c === comma) { row.push(cell); cell = ""; }
    else if (c === "\n" || c === "\r") {
      if (c === "\r" && source[i + 1] === "\n") i++;
      row.push(cell);
      if (row.length > 1 || row[0] !== "") rows.push(row);
      row = [];
      cell = "";
    } else cell += c;
  }
  row.push(cell);
  if (row.length > 1 || row[0] !== "") rows.push(row);
  return rows;
}

/** An item as the other tool describes it, in its own words. */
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

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/** Reads dates such as "2024-03-01 10:00", "01/Mar/24 10:00 AM" and "3/1/2024 10:00:00 AM". */
export function readDate(text: string): string | null {
  const value = text.trim();
  const jira = /^(\d{1,2})[/-]([A-Za-z]{3})[/-](\d{2,4})(?:\s+(\d{1,2}):(\d{2})(?:\s*([AP])M)?)?/i.exec(value);
  let date: Date;
  if (jira) {
    const [, day, month, year, hour = "0", minute = "0", half] = jira;
    const at = MONTHS.indexOf(month!.toLowerCase());
    if (at < 0) return null;
    const hours = half ? (Number(hour) % 12) + (half.toUpperCase() === "P" ? 12 : 0) : Number(hour);
    date = new Date(Number(year) + (year!.length === 2 ? 2000 : 0), at, Number(day), hours, Number(minute));
  } else date = new Date(value);
  return value && !Number.isNaN(date.getTime()) ? date.toISOString() : null;
}

/** Works out which tool a file is from, and reads its items. */
export function readExport(text: string): Foreigners {
  const [head = [], ...rows] = parseCsv(text);
  const names = head.map((name) => name.trim().toLowerCase());
  const columns = (...wanted: string[]) => names.flatMap((name, i) => (wanted.includes(name) ? [i] : []));
  const reader = (...wanted: string[]) => {
    const found = columns(...wanted);
    return { all: (row: string[]) => found.map((i) => (row[i] ?? "").trim()).filter(Boolean), one: (row: string[]) => found.map((i) => (row[i] ?? "").trim()).find(Boolean) ?? "" };
  };
  const number = (value: string) => (value !== "" && Number.isFinite(Number(value)) ? Number(value) : null);

  if (names.includes("issue key") && names.includes("summary")) {
    const key = reader("issue key"), id = reader("issue id"), type = reader("issue type"), title = reader("summary"), description = reader("description");
    const state = reader("status"), priority = reader("priority"), assignee = reader("assignee"), created = reader("created"), sprint = reader("sprint"), labels = reader("labels");
    const parent = reader("parent key", "parent", "parent id", "custom field (epic link)", "epic link"), points = reader("custom field (story points)", "custom field (story point estimate)", "story points"), comment = reader("comment", "comments");
    // A parent can be named by its key or by an inner number.
    const keys = new Map(rows.map((row) => [id.one(row), key.one(row)]));
    const items = rows.filter((row) => key.one(row)).map((row): Foreign => ({
      source: `jira:${key.one(row)}`, key: key.one(row), type: type.one(row), title: title.one(row), description: description.one(row), state: state.one(row), priority: priority.one(row),
      points: number(points.one(row)), assignee: assignee.one(row), parent: keys.get(parent.one(row)) ?? parent.one(row), sprint: sprint.all(row).at(-1) ?? "", tags: labels.all(row), created: readDate(created.one(row)),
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
        points: number(points.one(row)), assignee: assignee.one(row), parent: parent.one(row) || outer, sprint: sprint.one(row).split("\\").slice(1).join(" / "), tags: tags.one(row).split(";").map((t) => t.trim()).filter(Boolean), created: readDate(created.one(row)), comments: [],
      };
    });
    return { tool: "azure", items };
  }
  throw new Error("This is not an export from Jira or Azure DevOps. A Jira file has the columns Issue key and Summary, one from Azure DevOps has ID and Work Item Type.");
}

/** What each of the other tool's words becomes here. */
export interface Mapping {
  types: Record<string, Kind>;
  states: Record<string, string>;
  /** Without an entry, or an empty one, an item stays unassigned or in the backlog. */
  people: Record<string, string>;
  sprints: Record<string, string>;
}

const guessKind = (type: string): Kind => {
  const name = type.toLowerCase();
  if (/epic|initiative/.test(name)) return "epic";
  if (/feature/.test(name)) return "feature";
  if (/bug|defect|incident/.test(name)) return "bug";
  if (/task|issue/.test(name) && !/user/.test(name)) return "task";
  return "story";
};

function guessState(name: string, states: StateDef[]) {
  const wanted = name.toLowerCase().replace(/[^a-z]/g, "");
  const same = states.find((s) => s.name.toLowerCase().replace(/[^a-z]/g, "") === wanted);
  const category = /done|closed|resolved|completed|removed|released|cancel|wont/.test(wanted) ? "done" : /progress|active|doing|review|test|commit|started|develop/.test(wanted) ? "active" : "todo";
  return (same ?? states.find((s) => s.category === category) ?? states[0]!).id;
}

function guessPerson(name: string, members: Member[]) {
  // Azure DevOps writes "Name <email>".
  const [, shown = name, email = ""] = /^(.*?)\s*<([^>]+)>$/.exec(name) ?? [];
  const is = (value: string) => value.trim().toLowerCase();
  return members.find((m) => [is(email), is(name)].includes(is(m.email)) || is(m.name) === is(shown))?.id ?? "";
}

const words = (values: string[]) => [...new Set(values.filter(Boolean))].sort((a, b) => a.localeCompare(b));

export function guess(items: Foreign[], { states, members }: { states: StateDef[]; members: Member[] }, sprints: Sprint[]): Mapping {
  const map = <T>(values: string[], pick: (value: string) => T) => Object.fromEntries(words(values).map((value) => [value, pick(value)]));
  return {
    types: map(items.map((i) => i.type), guessKind),
    states: map(items.map((i) => i.state), (name) => guessState(name, states)),
    people: map(items.map((i) => i.assignee), (name) => guessPerson(name, members)),
    sprints: map(items.map((i) => i.sprint), (name) => sprints.find((s) => s.name.toLowerCase() === name.toLowerCase())?.id ?? ""),
  };
}

const LEVEL: Record<Kind, number> = { epic: 0, feature: 1, story: 2, bug: 2, task: 3 };

/** Priorities here go from 1 to 4. */
function priorityOf(name: string) {
  const word = name.toLowerCase();
  if (/^\d$/.test(word)) return Math.min(4, Math.max(1, Number(word)));
  if (/highest|blocker|critical|urgent/.test(word)) return 1;
  if (/high|major/.test(word)) return 2;
  return /low|minor|trivial/.test(word) ? 4 : 3;
}

export interface Ready {
  source: string;
  /** Source of the item it belongs under, replaced by a number when it is sent. */
  under: string | null;
  body: Record<string, unknown>;
}

/** Items as they are sent, level by level, so that parents exist before what is under them. */
export function prepare({ tool, items }: Foreigners, mapping: Mapping, defaultState: string): Ready[][] {
  const byKey = new Map(items.map((item) => [item.key, item]));
  const kindOf = (item: Foreign) => mapping.types[item.type] ?? "story";
  const levels: Ready[][] = [[], [], [], []];
  for (const item of items) {
    const type = kindOf(item);
    const parent = byKey.get(item.parent);
    const fits = parent && parent !== item && LEVEL[kindOf(parent)] < LEVEL[type];
    const notes = [`Imported from ${tool === "jira" ? "Jira" : "Azure DevOps"}, where it was ${item.key}.`];
    if (item.assignee && !mapping.people[item.assignee]) notes.push(`It was assigned to ${item.assignee}.`);
    if (item.sprint && !mapping.sprints[item.sprint]) notes.push(`It was in ${item.sprint}.`);
    if (item.parent && !fits) notes.push(`It belonged to ${item.parent}.`);
    const note = notes.join(" ");
    levels[LEVEL[type]]!.push({
      source: item.source,
      under: fits ? parent.source : null,
      body: {
        source: item.source, type, title: item.title.slice(0, 200) || item.key, description: `${item.description.slice(0, 19_000)}\n\n${note}`.trim(),
        state: mapping.states[item.state] ?? defaultState, priority: priorityOf(item.priority), points: item.points !== null && item.points >= 0 && item.points <= 1000 ? item.points : null,
        assignee_id: mapping.people[item.assignee] || null, sprint_id: mapping.sprints[item.sprint] || null,
        tags: [...new Set(item.tags.map((t) => t.slice(0, 30)))].slice(0, 20), created_at: item.created, comments: item.comments.slice(-500),
      },
    });
  }
  return levels.filter((level) => level.length > 0);
}

interface Done {
  source: string;
  number: number;
  existed: boolean;
}

/** Sends everything in batches. Can be repeated after a failure: what is there already is
 *  not brought in twice. */
export async function send(path: ProjectPath, levels: Ready[][], onProgress: (sent: number) => void) {
  const numbers = new Map<string, number>();
  let sent = 0;
  let existed = 0;
  for (const level of levels) {
    for (let at = 0; at < level.length; at += 50) {
      const batch = level.slice(at, at + 50);
      const items = batch.map(({ under, body }) => ({ ...body, parent: (under && numbers.get(under)) ?? null }));
      const done = await request<Done[]>("POST", `${projectAt(path)}/import`, { items });
      for (const item of done) numbers.set(item.source, item.number);
      existed += done.filter((item) => item.existed).length;
      sent += batch.length;
      onProgress(sent);
    }
  }
  return { added: sent - existed, existed };
}
