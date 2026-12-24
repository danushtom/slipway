import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { api } from "./api";
import type { Definition, Group, Project, ProjectPath, Sprint } from "./api";
import { timeZone } from "./charts";
import { useToday } from "./hooks";
import type { Option } from "./SearchSelect";
import { kindOptions, memberOptions, priorityOptions, sprintOptions, stateOptions } from "./SearchSelect";
import { CATEGORIES } from "./states";

/** Items that fit a definition, page by page. */
export function useSearch(path: ProjectPath, definition: Definition, limit?: number) {
  const today = useToday();
  const tz = timeZone();
  return useInfiniteQuery({
    queryKey: ["search", path, definition, today, tz, limit],
    queryFn: ({ pageParam, signal }) => api.search(path, { definition, today, tz, after: pageParam, limit }, signal),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
    placeholderData: (previous, query) => (query?.queryKey[1] === path ? previous : undefined),
  });
}

export function useBreakdown(path: ProjectPath, definition: Definition, by: string) {
  const today = useToday();
  const tz = timeZone();
  return useQuery({
    queryKey: ["breakdown", path, definition, by, today, tz],
    queryFn: () => api.breakdown(path, { definition, today, tz, by }),
  });
}

/** Values are numbers, words and null; options need one kind of key for all of them. */
export const toKey = (value: string | number | null) => JSON.stringify(value);
export const fromKey = (key: string) => JSON.parse(key) as string | number | null;

/** The values a field can have, as options keyed by `toKey`. */
export function valuesOf(field: string, project: Project, sprints: Sprint[]): Option[] {
  const keyed = (options: Option[], number = false) => options.map((o) => ({ ...o, value: toKey(number ? Number(o.value) : o.value) }));
  switch (field) {
    case "state": return keyed(stateOptions(project.states));
    case "category": return keyed(CATEGORIES.map((c) => ({ value: c.id, label: c.label })));
    case "type": return keyed(kindOptions());
    case "priority": return keyed(priorityOptions, true);
    case "assignee": return [{ value: toKey("@me"), label: "Me" }, { value: toKey(null), label: "Nobody" }, ...keyed(memberOptions(project.members))];
    case "sprint": return [{ value: toKey("@current"), label: "The current sprint" }, { value: toKey(null), label: "The backlog" }, ...keyed(sprintOptions(sprints))];
    default: {
      const own = project.fields.find((f) => `field:${f.id}` === field);
      return [{ value: toKey(null), label: "None" }, ...keyed((own?.options ?? []).map((o) => ({ value: o.id, label: o.name })))];
    }
  }
}

const NO_VALUE: Record<string, string> = { assignee: "Nobody", sprint: "Backlog", tags: "No tags" };

/** Name and icon of a group in a breakdown. */
export function labelOf(by: string, value: Group["value"], project: Project, sprints: Sprint[]): { label: string; icon?: ReactNode } {
  if (value === null) return { label: NO_VALUE[by] ?? "None" };
  const known = valuesOf(by, project, sprints).find((o) => o.value === toKey(value));
  return known ?? { label: by === "assignee" ? "Former member" : String(value) };
}
