import type { Condition, Definition, Project, Test } from "./api";

export type ColumnType = "text" | "number" | "choice" | "person" | "sprint" | "tags" | "day" | "moment";

/** Something a query can ask about. */
export interface Column {
  id: string;
  label: string;
  type: ColumnType;
}

export const TESTS: Record<ColumnType, { id: Test; label: string }[]> = {
  text: [{ id: "contains", label: "contains" }, { id: "not_contains", label: "doesn't contain" }, { id: "is", label: "is exactly" }, { id: "empty", label: "is empty" }, { id: "not_empty", label: "is filled in" }],
  number: [{ id: "is", label: "is" }, { id: "min", label: "is at least" }, { id: "max", label: "is at most" }, { id: "empty", label: "is empty" }, { id: "not_empty", label: "is filled in" }],
  choice: [{ id: "is", label: "is" }, { id: "is_not", label: "is not" }],
  person: [{ id: "is", label: "is" }, { id: "is_not", label: "is not" }],
  sprint: [{ id: "is", label: "is" }, { id: "is_not", label: "is not" }],
  tags: [{ id: "is", label: "include" }, { id: "is_not", label: "don't include" }, { id: "empty", label: "are empty" }, { id: "not_empty", label: "are filled in" }],
  day: [{ id: "within", label: "is in the next days:" }, { id: "min", label: "is on or after" }, { id: "max", label: "is on or before" }, { id: "is", label: "is" }, { id: "empty", label: "is empty" }, { id: "not_empty", label: "is filled in" }],
  moment: [{ id: "within", label: "was in the last days:" }, { id: "min", label: "was on or after" }, { id: "max", label: "was on or before" }, { id: "is", label: "was on" }],
};

const BUILT_IN: Column[] = [
  { id: "title", label: "Title", type: "text" },
  { id: "state", label: "State", type: "choice" },
  { id: "category", label: "Progress", type: "choice" },
  { id: "type", label: "Type", type: "choice" },
  { id: "priority", label: "Priority", type: "choice" },
  { id: "points", label: "Points", type: "number" },
  { id: "assignee", label: "Assignee", type: "person" },
  { id: "sprint", label: "Sprint", type: "sprint" },
  { id: "tags", label: "Tags", type: "tags" },
  { id: "created", label: "Created", type: "moment" },
  { id: "updated", label: "Last changed", type: "moment" },
];

const OWN_TYPES = { text: "text", number: "number", date: "day", choice: "choice" } as const;

export function columnsOf(project: Pick<Project, "fields">): Column[] {
  return [...BUILT_IN, ...project.fields.map((f) => ({ id: `field:${f.id}`, label: f.name, type: OWN_TYPES[f.kind] }))];
}

/** What results can be sorted by, starting with the order of the backlog. */
export function sortsOf(project: Pick<Project, "fields">): Pick<Column, "id" | "label">[] {
  const sortable = columnsOf(project).filter((c) => c.id === "priority" || ["text", "number", "day", "moment"].includes(c.type));
  return [{ id: "rank", label: "Backlog order" }, ...sortable, { id: "number", label: "Number" }];
}

export const takesValue = (test: Test) => test !== "empty" && test !== "not_empty";

export function isComplete(condition: Condition) {
  return !takesValue(condition.test) || (condition.values.length > 0 && condition.values.every((v) => v !== ""));
}

/** Leaves out conditions that are still being filled in, and ones about removed fields. */
export function runnable(definition: Definition, project: Pick<Project, "fields">): Definition {
  const known = new Set(columnsOf(project).map((c) => c.id));
  const sort = definition.sort && sortsOf(project).some((s) => s.id === definition.sort!.field) ? definition.sort : null;
  return { ...definition, sort, conditions: definition.conditions.filter((c) => known.has(c.field) && isComplete(c)) };
}

/** A definition as the AI gives it: every value is a text, and nothing is an empty one. */
export interface Said { match: Definition["match"]; conditions: { field: string; test: Test; values: string[] }[]; sort_by: string; descending: boolean; missing: string }

/** Makes a definition of it, and leaves out what the project does not have. */
export function fromSaid(said: Said, project: Pick<Project, "fields">): Definition {
  const columns = columnsOf(project);
  const conditions = said.conditions.flatMap(({ field, test, values }): Condition[] => {
    const type = columns.find((one) => one.id === field)?.type;
    if (!type || !TESTS[type].some((one) => one.id === test)) return [];
    const number = type === "number" || field === "priority" || test === "within";
    const value = (text: string) => (text === "" ? null : number ? Number(text) : text);
    return [{ field, test, values: takesValue(test) ? values.map(value).filter((one) => !Number.isNaN(one)) : [] }];
  });
  return runnable({ match: said.match, conditions, sort: said.sort_by ? { field: said.sort_by, descending: said.descending } : null }, project);
}

export const EVERYTHING: Definition = { match: "all", conditions: [], sort: null };
export const NOT_FINISHED: Definition = { match: "all", conditions: [{ field: "category", test: "is_not", values: ["done"] }], sort: null };

/** The address of the queries page with this already chosen, for links out of charts. */
export function queryLink(definition: Definition) {
  return `queries?where=${encodeURIComponent(JSON.stringify(definition))}`;
}
/** Items that are not finished and have one more thing in common. Nobody and nothing is null. */
export const queriesWith = (field: string, value: Condition["values"][number]) => queryLink({ ...NOT_FINISHED, conditions: [...NOT_FINISHED.conditions, { field, test: "is", values: [value] }] });
/** Reads what such a link asks for. Someone may have changed it, so anything odd is left out. */
export function fromLink(text: string | null): Definition | null {
  try {
    const read = JSON.parse(text ?? "null") as Definition | null;
    const fine = read && (read.match === "all" || read.match === "any") && Array.isArray(read.conditions) && read.conditions.length <= 20 && read.conditions.every((one) => typeof one?.field === "string" && typeof one.test === "string" && Array.isArray(one.values));
    return fine ? { match: read.match, conditions: read.conditions.map(({ field, test, values }) => ({ field, test, values })), sort: null } : null;
  } catch {
    return null;
  }
}
