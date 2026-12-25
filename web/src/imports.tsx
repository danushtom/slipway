import { useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { useState } from "react";
import { api, projectAt, request } from "./api";
import type { Kind, OrgMember, OrgRole, Sprint } from "./api";
import { Button } from "./components/ui/button";
import { useProject } from "./data";
import { docs } from "./docs";
import type { Leaf } from "./docs";
import { saveText } from "./exporting";
import { Columns, ImportDialog } from "./ImportDialog";
import type { Plan, Planned } from "./ImportDialog";
import { check, guess, isPlain, mapWords, prepare, prepareOwn, readExport, readOwn, send, targetsOf } from "./importing";
import type { Entry, Fate, Foreigners, Mapping, OwnTable, Rules } from "./importing";
import { pageAt, readPages } from "./pageFiles";
import type { PageFile } from "./pageFiles";
import { SearchSelect, kindOptions, memberOptions, sprintOptions, stateOptions } from "./SearchSelect";
import type { Option } from "./SearchSelect";
import { csvLine, dayReader, guessColumns, readTable } from "./tables";
import type { Table, Target } from "./tables";
import type { TestStep } from "./testing";

// ---- Work items ----

type Items = { rules: Rules } & ({ from: "tool"; data: Foreigners; mapping: Mapping } | ({ from: "table" } & OwnTable));

const TOOLS = { jira: "Jira", azure: "Azure DevOps" };

export function ItemImport({ onClose }: { onClose: () => void }) {
  const { path, project, sprints } = useProject();
  const client = useQueryClient();
  const isAdmin = project.role === "admin";

  async function read([file]: File[]): Promise<Items> {
    const text = await file!.text();
    const data = readExport(text);
    const rules = { update_known: false };
    if (data) return { from: "tool", rules, data, mapping: guess(data.items, project, sprints) };
    return { from: "table", rules, ...readOwn(text, project, sprints) };
  }
  async function plan(found: Items, onProgress: (share: number) => void): Promise<Plan<{ entries: Entry[]; fates: Fate[]; rules: Rules; numbers: Map<number, number> }>> {
    const entries = found.from === "tool" ? prepare(found.data, found.mapping, project.states[0]!.id) : prepareOwn(found, project);
    // Only admins can bring in what others said, and when.
    if (!isAdmin) for (const { body } of entries) for (const name of ["comments", "created_at"]) delete body[name];
    const fates = await check(path, entries, found.rules, (done) => onProgress(done / entries.length));
    const lines = entries.map((entry, i): Planned => ({ label: entry.label, title: entry.title, ...fates[i]! }));
    return { lines, data: { entries, fates, rules: found.rules, numbers: new Map() } };
  }
  return (
    <ImportDialog
      title="Import work items" noun={["item", "items"]} accept=".csv,.tsv,.txt,text/csv" onClose={onClose} read={read} plan={plan}
      intro="Any CSV file works, with a row for each item: from a spreadsheet, Jira, Azure DevOps, Trello, or an export from here that you changed. You see what would happen before anything does."
      example={{ name: "example items.csv", text: EXAMPLE }}
      ready={(found) => (found.from === "table" && !["title", "key"].some((id) => found.columns.includes(id)) ? "Choose which column holds the title." : null)}
      send={async ({ data: { entries, fates, rules, numbers } }, onProgress) => {
        const due = fates.filter((fate) => fate.outcome === "created" || fate.outcome === "changed").length;
        const known = fates.filter((fate) => fate.number !== null).length;
        try {
          await send(path, entries, fates, rules, numbers, () => onProgress((numbers.size - known) / due));
        } finally {
          client.invalidateQueries();
        }
      }}
      options={(found, change) => (
        <>
          {found.from === "tool" ? <p><span className="font-medium">{found.data.items.length.toLocaleString()} items</span> from {TOOLS[found.data.tool]}. Check what becomes what.</p> : (
            <Columns
              table={found.table} columns={found.columns} targets={targetsOf(project)}
              onChange={(columns) => change({ ...found, columns, mapping: mapWords(found.table, columns, project, sprints, found.mapping) })}
            />
          )}
          {found.from === "table" && !found.columns.includes("type") && (
            <div className="flex items-center gap-3"><span>New items are of type</span><SearchSelect label="Type" className="w-36" value={found.type} options={kindOptions()} onChange={(type) => change({ ...found, type: type as Kind })} /></div>
          )}
          <Words mapping={found.mapping} onChange={(mapping) => change({ ...found, mapping })} />
          {(found.from === "tool" || found.columns.includes("key")) && (
            <label className="flex items-start gap-2.5">
              <input type="checkbox" className="mt-0.5 size-4 accent-primary" checked={found.rules.update_known} onChange={(e) => change({ ...found, rules: { update_known: e.target.checked } })} />
              <span>Bring items up to date that came in before<span className="block text-muted-foreground">Otherwise they stay as they are now. Nothing is ever brought in twice.</span></span>
            </label>
          )}
          {found.from === "tool" && <p className="text-muted-foreground">Who or what is not matched is noted in the item's description. Attached files are not part of an export.{!isAdmin && " Only admins can bring in comments and dates, so those are left out."}</p>}
        </>
      )}
    />
  );
}

const EXAMPLE = [
  ["Title", "Type", "State", "Priority", "Points", "Assignee", "Sprint", "Parent", "Tags", "Description"],
  ["Pay by card", "Feature", "To do", "High", "", "", "", "", "payments", "Guests can pay when they book."],
  ["Card form", "Story", "To do", "Normal", "3", "", "", "Pay by card", "payments; web", "Number, date and code."],
  ["Refuse expired cards", "Task", "To do", "Normal", "1", "", "", "Card form", "", ""],
].map(csvLine).join("");

/** What the words in a file become. Those that mean the same here are only counted. */
function Words({ mapping, onChange }: { mapping: Mapping; onChange: (mapping: Mapping) => void }) {
  const { project, sprints } = useProject();
  const [all, setAll] = useState(false);
  const groups: { name: keyof Mapping; title: string; options: Option[] }[] = [
    { name: "types", title: "Types", options: kindOptions() },
    { name: "states", title: "States", options: stateOptions(project.states) },
    { name: "people", title: "People", options: [{ value: "", label: "Unassigned" }, ...memberOptions(project.members)] },
    { name: "sprints", title: "Sprints", options: [{ value: "", label: "Backlog" }, ...sprintOptions(sprints)] },
  ];
  // What was the same when the file came in stays out of sight, whatever is chosen since.
  const plain = groups.flatMap(({ name }) => Object.keys(mapping[name]).filter((word) => isPlain(name, word, project, sprints)));
  const total = groups.reduce((sum, { name }) => sum + Object.keys(mapping[name]).length, 0);
  if (total === 0) return null;
  return (
    <div className="grid gap-4">
      {groups.map(({ name, title, options }) => {
        const words = Object.entries(mapping[name]).filter(([word]) => all || !isPlain(name, word, project, sprints));
        if (words.length === 0) return null;
        return (
          <div key={name} className="grid gap-2">
            <h3 className="font-medium">{title}</h3>
            <ul className="grid gap-x-6 gap-y-1.5 sm:grid-cols-2">
              {words.map(([word, value]) => (
                <li key={word} className="flex items-center gap-2">
                  <span className="min-w-0 flex-1 truncate" title={word}>{word}</span>
                  <SearchSelect label={`${word} becomes`} size="sm" className="w-40 shrink-0" value={value} options={options} onChange={(next) => onChange({ ...mapping, [name]: { ...mapping[name], [word]: next } })} />
                </li>
              ))}
            </ul>
          </div>
        );
      })}
      {plain.length > 0 && !all && <p className="text-muted-foreground">{plain.length === total ? "All types, states, people and sprints" : `${plain.length} other ${plain.length === 1 ? "word" : "words"}`} have the same name here. <button type="button" className="text-primary underline underline-offset-2" onClick={() => setAll(true)}>Show them</button></p>}
    </div>
  );
}

// ---- Anything else that is a table ----

interface Mapped {
  table: Table;
  columns: (string | null)[];
}

type Row = { label: string; get: (id: string) => string; has: (id: string) => boolean };

function rowsIn({ table, columns }: Mapped): Row[] {
  const at = (id: string) => columns.indexOf(id);
  return table.rows.map((row) => ({ label: `Row ${row.line}`, has: (id) => at(id) >= 0, get: (id) => (row.cells[at(id)] ?? "").trim() }));
}

/** An import whose columns just have to be matched. */
function TableImport<P>(props: {
  title: string; intro: ReactNode; noun: [string, string]; targets: Target[]; needs: string; example: { name: string; text: string }; onClose: () => void;
  plan: (rows: Row[]) => Promise<Plan<P>>;
  send: (plan: Plan<P>, onProgress: (share: number) => void) => Promise<ReactNode | void>;
}) {
  const { targets, needs } = props;
  return (
    <ImportDialog<Mapped, P>
      {...props} accept=".csv,.tsv,.txt,text/csv"
      read={async ([file]) => { const table = readTable(await file!.text()); return { table, columns: guessColumns(table.head, targets) }; }}
      ready={({ columns }) => (columns.includes(needs) ? null : `Choose which column holds the ${targets.find((t) => t.id === needs)!.label.toLowerCase()}.`)}
      options={(found, change) => <Columns table={found.table} columns={found.columns} targets={targets} onChange={(columns) => change({ ...found, columns })} />}
      plan={(found) => props.plan(rowsIn(found))}
    />
  );
}

const SPRINT: Target[] = [
  { id: "name", label: "Name", names: ["sprint", "title", "iteration"] }, { id: "start", label: "First day", names: ["start", "start date", "starts", "from"] },
  { id: "end", label: "Last day", names: ["end", "end date", "finish date", "ends", "to", "until"] }, { id: "goal", label: "Goal", names: ["description", "notes"] },
];

export function SprintImport({ onClose }: { onClose: () => void }) {
  const { path, sprints } = useProject();
  const client = useQueryClient();
  type Todo = { old: Sprint | undefined; value: Omit<Sprint, "id"> };
  async function plan(rows: Row[]): Promise<Plan<Todo[]>> {
    const readDay = dayReader(rows.flatMap((row) => [row.get("start"), row.get("end")]));
    const data: Todo[] = [];
    const seen = new Set<string>();
    const lines = rows.map((row): Planned => {
      const name = row.get("name");
      const old = sprints.find((s) => s.name.toLowerCase() === name.toLowerCase());
      const [start, end] = [readDay(row.get("start")) ?? old?.start, readDay(row.get("end")) ?? old?.end];
      const line = { label: row.label, title: name };
      const wrong = (problem: string): Planned => ({ ...line, outcome: "wrong", problem });
      if (!name) return wrong("It has no name.");
      if (seen.has(name.toLowerCase())) return wrong("This sprint is in the file twice.");
      if (!start || !end) return wrong("It needs a first and a last day.");
      if (end < start) return wrong("It ends before it starts.");
      seen.add(name.toLowerCase());
      const value = { name, start, end, goal: row.has("goal") ? row.get("goal") : (old?.goal ?? "") };
      const changes = old ? (["start", "end", "goal"] as const).filter((id) => old[id] !== value[id]).map((id) => ({ field: SPRINT.find((t) => t.id === id)!.label, from: old[id] || null, to: value[id] || null })) : [];
      if (old && changes.length === 0) return { ...line, outcome: "same" };
      data.push({ old, value });
      return { ...line, outcome: old ? "changed" : "created", changes };
    });
    return { lines, data };
  }
  return (
    <TableImport
      title="Import sprints" noun={["sprint", "sprints"]} targets={SPRINT} needs="name" onClose={onClose} plan={plan}
      intro="A CSV file with a row for each sprint: its name, first day, last day and goal. A sprint that has the same name here is changed."
      example={{ name: "example sprints.csv", text: [["Name", "First day", "Last day", "Goal"], ["Sprint 1", "2027-01-04", "2027-01-17", "Guests can book a berth"]].map(csvLine).join("") }}
      send={async ({ data }, onProgress) => {
        const total = data.length;
        try {
          // Taken off the list one by one, so a second try goes on where the first stopped.
          for (let next = data[0]; next; next = data[0]) {
            await (next.old ? api.updateSprint(path, { ...next.old, ...next.value }) : api.createSprint(path, next.value));
            data.shift();
            onProgress(1 - data.length / total);
          }
        } finally {
          client.invalidateQueries({ queryKey: ["sprints", path] });
        }
      }}
    />
  );
}

const CASE: Target[] = [
  { id: "title", label: "Title", names: ["name", "test case", "summary", "scenario"] }, { id: "number", label: "Number" },
  { id: "area", label: "Area", names: ["section", "suite", "folder", "area path", "component", "module"] }, { id: "items", label: "Checks", names: ["requirement", "requirements", "references", "covers"] },
  { id: "action", label: "Action", names: ["step action", "steps", "step description", "test step action", "steps (step)"] }, { id: "expected", label: "Expected", names: ["step expected", "expected result", "expected results", "steps (expected result)"] },
];

export function CaseImport({ onClose }: { onClose: () => void }) {
  const { path, project } = useProject();
  const client = useQueryClient();
  type Case = { label: string; number?: number; title?: string; area?: string; items?: number[]; steps?: TestStep[] };
  const batch = (cases: Case[], preview: boolean) => request<Fate[]>("POST", `${projectAt(path)}/tests/batch`, { cases, preview });
  async function inBatches(cases: Case[], preview: boolean, onDone?: (count: number) => void) {
    const fates: Fate[] = [];
    for (let at = 0; at < cases.length; at += 100) {
      fates.push(...(await batch(cases.slice(at, at + 100), preview)));
      onDone?.(fates.length);
    }
    return fates;
  }
  async function plan(rows: Row[]): Promise<Plan<Case[]>> {
    const cases: Case[] = [];
    let last = "";
    for (const row of rows) {
      const [title, number] = [row.get("title"), Number(row.get("number")) || undefined];
      const name = `${number ?? ""} ${title}`.trim();
      // The steps that follow leave the title out, or say it again.
      if (cases.length === 0 || (name !== "" && name !== last)) {
        last = name;
        const items = row.get("items").split(/[;,\s]+/).map((key) => key.toUpperCase().split("-")).filter(([key]) => key === project.key).map(([, n]) => Number(n));
        cases.push({ label: row.label, number, title: title || undefined, ...(row.has("area") && { area: row.get("area") }), ...(row.has("items") && { items }), ...(row.has("action") && { steps: [] }) });
      }
      const [action, expected] = [row.get("action"), row.get("expected")];
      if (action || expected) cases.at(-1)!.steps?.push({ action: action || "Look at the result", expected });
    }
    const fates = await inBatches(cases, true);
    const lines = cases.map((c, i): Planned => ({ label: c.label, title: c.title ?? `T-${c.number}`, ...fates[i]! }));
    return { lines, data: cases.filter((_, i) => ["created", "changed"].includes(fates[i]!.outcome)) };
  }
  return (
    <TableImport
      title="Import test cases" noun={["test case", "test cases"]} targets={CASE} needs="title" onClose={onClose} plan={plan}
      intro="A CSV file with a row for each step. Only the first row of a test case needs its title. Files from Azure DevOps and TestRail look like this too, and so does an export from here."
      example={{ name: "example test cases.csv", text: [["Title", "Area", "Action", "Expected"], ["Reserve a berth", "Booking", "Open the harbour page", "Free berths are shown"], ["", "", "Choose a berth and two nights", "The price for two nights is shown"]].map(csvLine).join("") }}
      send={async ({ data }, onProgress) => {
        const total = data.length;
        try {
          while (data.length > 0) {
            await batch(data.slice(0, 100), false);
            data.splice(0, 100);
            onProgress(1 - data.length / total);
          }
        } finally {
          client.invalidateQueries({ queryKey: ["tests", path] });
        }
      }}
    />
  );
}

const PERSON: Target[] = [{ id: "email", label: "Email", names: ["email address", "e-mail", "mail", "user"] }, { id: "role", label: "Role" }, { id: "position", label: "Position", names: ["job title", "job", "title", "function"] }];

export function PeopleImport({ slug, members, mailed, onClose }: { slug: string; members: OrgMember[]; mailed: boolean; onClose: () => void }) {
  const client = useQueryClient();
  type Guest = { email: string; role: OrgRole; position: string };
  const [links] = useState<string[][]>([]);
  const [silent, setSilent] = useState(0);
  async function plan(rows: Row[]): Promise<Plan<Guest[]>> {
    const data: Guest[] = [];
    const seen = new Set<string>();
    const lines = rows.map((row): Planned => {
      const email = row.get("email").toLowerCase();
      const line = { label: row.label, title: email || "Nobody" };
      const role = row.get("role").toLowerCase();
      if (!/^\S+@\S+$/.test(email)) return { ...line, outcome: "wrong", problem: "This is not an email address." };
      if (row.get("position").length > 60) return { ...line, outcome: "wrong", problem: "The position can be up to 60 characters." };
      if (role === "owner") return { ...line, outcome: "wrong", problem: "Invite them as admin or member. An owner can promote them later." };
      if (role && role !== "admin" && role !== "member") return { ...line, outcome: "wrong", problem: `There is no role called ${row.get("role")}. It can be admin or member.` };
      if (seen.has(email) || members.some((m) => m.email === email)) return { ...line, outcome: "known" };
      seen.add(email);
      data.push({ email, role: role === "admin" ? "admin" : "member", position: row.get("position") });
      return { ...line, outcome: "created" };
    });
    return { lines, data };
  }
  return (
    <TableImport
      title="Invite people from a file" noun={["person", "people"]} targets={PERSON} needs="email" onClose={onClose} plan={plan}
      intro={`A CSV file with an email address in each row. It can also have their position, and a role for those who should be admin.${mailed ? " Everyone gets an email with their own link." : " You get a private link for each to pass on."}`}
      example={{ name: "example people.csv", text: [["Email", "Position", "Role"], ["kim@example.com", "Developer", "member"]].map(csvLine).join("") }}
      send={async ({ data }, onProgress) => {
        const total = data.length;
        try {
          for (let next = data[0]; next; next = data[0]) {
            const { email, token, mailed: sent } = await api.invite(slug, next);
            if (!sent) setSilent((count) => count + 1);
            links.push([email, `${window.location.origin}/join/${token}`]);
            data.shift();
            onProgress(1 - data.length / total);
          }
        } finally {
          client.invalidateQueries({ queryKey: ["invitations", slug] });
        }
        return (
          <div className="flex flex-wrap items-center gap-3">
            <p className="min-w-60 flex-1 text-muted-foreground">{!mailed || silent === links.length ? "Send everyone their link." : silent > 0 ? `The emails are on their way, but for ${silent} that could not be sent. Pass those links on yourself.` : "The emails are on their way. You can also pass the links on yourself."} They are shown only now, and work once, within 7 days.</p>
            <Button variant="outline" onClick={() => saveText(`\uFEFF${[["Email", "Link"], ...links].map(csvLine).join("")}`, "invitations.csv")}>Save the links</Button>
          </div>
        );
      }}
    />
  );
}

// ---- Pages ----

export function PageImport({ pages, onClose }: { pages: Leaf[]; onClose: () => void }) {
  const { path } = useProject();
  const client = useQueryClient();
  type Found = { files: PageFile[]; under: string };
  type Todo = { file: PageFile; old: Leaf | null; rev?: number; fate: Planned["outcome"] };
  type Work = { under: string | null; todo: Todo[]; ids: Map<string, string> };
  const nameOf = (titles: string[]) => titles.join("\n").toLowerCase();
  async function plan({ files, under }: Found, onProgress: (share: number) => void): Promise<Plan<Work>> {
    const ids = new Map<string, string>();
    const todo: Todo[] = [];
    for (const file of files) {
      const titles = [...file.above, file.title];
      const old = pageAt(pages, under || null, titles);
      if (old) ids.set(nameOf(titles), old.id);
      // Folders without a page of their own come in empty, and leave the page that is here.
      const now = old && file.body ? await docs.page(path, old.id) : null;
      const same = old && (!now || now.body === file.body);
      todo.push({ file, old, rev: now?.rev, fate: same ? "same" : old ? "changed" : "created" });
      onProgress(todo.length / files.length);
    }
    const lines = todo.map(({ file, fate }): Planned => ({ label: file.above.length ? `${file.above.join(" / ")} /` : "", title: file.title, outcome: fate }));
    return { lines, data: { under: under || null, todo: todo.filter((t) => t.fate !== "same"), ids } };
  }
  return (
    <ImportDialog<Found, Work>
      title="Import pages" noun={["page", "pages"]} accept=".md,.markdown,.zip" multiple folder onClose={onClose} plan={plan}
      intro="Markdown files, a folder of them, or a ZIP file, such as an export from here, Notion or Obsidian. Folders become pages with the others under them. A page with the same title in the same place gets a new version, and its history is kept."
      read={async (files) => ({ files: await readPages(files), under: "" })}
      options={(found, change) => (
        <>
          <p><span className="font-medium">{found.files.length.toLocaleString()} {found.files.length === 1 ? "page" : "pages"}</span>. Pictures in the files are not brought in.</p>
          {pages.length > 0 && <div className="flex items-center gap-3"><span>Put them under</span><SearchSelect label="Put them under" growing className="w-60" value={found.under} onChange={(under) => change({ ...found, under })} options={[{ value: "", label: "Top level" }, ...pages.map((p) => ({ value: p.id, label: p.title }))]} /></div>}
        </>
      )}
      send={async ({ data: { under, todo, ids } }, onProgress) => {
        const total = todo.length;
        try {
          for (let next = todo[0]; next; next = todo[0]) {
            const { file, old, rev } = next;
            if (old) await docs.update(path, old.id, { rev, body: file.body });
            else {
              const parent = file.above.length ? (ids.get(nameOf(file.above)) ?? null) : under;
              const made = await docs.create(path, { title: file.title, body: file.body, parent });
              ids.set(nameOf([...file.above, file.title]), made.id);
            }
            todo.shift();
            onProgress(1 - todo.length / total);
          }
        } finally {
          for (const name of ["pages", "page"]) client.invalidateQueries({ queryKey: [name, path] });
        }
      }}
    />
  );
}
