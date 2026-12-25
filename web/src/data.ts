import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { InfiniteData, QueryClient } from "@tanstack/react-query";
import { createContext, useContext } from "react";
import { toast } from "sonner";
import { api, uploadFile } from "./api";
import type { Attachment, Beside, Comment, Filters, Item, ItemDetail, ItemFields, Page, Project, ProjectPath, Sprint, User } from "./api";
import { applyEdit, flatten, insertByRank, insertItem, matches, removeItem, withChanges } from "./lists";
import type { ItemPages } from "./lists";
import { changeNow, pendingId, pendingNumber, settle } from "./pending";
import { itemName } from "./ui";

export type NewItemFields = Partial<ItemFields> & Pick<ItemFields, "type" | "title">;

export interface ProjectContext {
  me: User;
  project: Project;
  /** The project's full name, for loading and caching. `project.key` is only for show. */
  path: ProjectPath;
  sprints: Sprint[];
  canEdit: boolean;
  openItem: (number: number) => void;
  newItem: (defaults?: Partial<ItemFields>) => void;
}

const Context = createContext<ProjectContext | null>(null);
export const ProjectProvider = Context;

/** The open project. Works anywhere inside its pages, the item panel included. */
export function useProject() {
  const context = useContext(Context);
  if (!context) throw new Error("useProject needs an open project around it");
  return context;
}

// ---- Reading ----

const paged = {
  initialPageParam: null as string | null,
  getNextPageParam: (last: Page<unknown>) => last.next,
};

export function useItems(key: ProjectPath, filters: Filters) {
  return useInfiniteQuery({
    queryKey: ["items", key, filters],
    queryFn: ({ pageParam, signal }) => api.items(key, filters, pageParam, signal),
    // Keeps the old list up while a filter changes, but never another project's.
    placeholderData: (previous, query) => (query?.queryKey[1] === key ? previous : undefined),
    ...paged,
  });
}

export function useComments(key: ProjectPath, number: number) {
  return useInfiniteQuery({
    queryKey: ["comments", key, number],
    queryFn: ({ pageParam }) => api.comments(key, number, pageParam),
    ...paged,
  });
}

export function useActivity(key: ProjectPath, number: number, enabled: boolean) {
  return useInfiniteQuery({
    queryKey: ["activity", key, number],
    queryFn: ({ pageParam }) => api.activity(key, number, pageParam),
    enabled,
    ...paged,
  });
}

export function useSprintProgress(key: ProjectPath) {
  return useQuery({ queryKey: ["sprint-progress", key], queryFn: () => api.sprintProgress(key) });
}

/** Refreshes everything that is worked out from a project's items. */
export function refreshLists(client: QueryClient, key: ProjectPath) {
  for (const name of ["items", "item-search", "sprint-progress", "burndown", "search", "breakdown", "capacity", "velocity"]) client.invalidateQueries({ queryKey: [name, key] });
}

// ---- Changing ----
//
// Every change shows on screen first and is then sent. If the server refuses, it is undone
// and a message says why. Changes to existing items go out one at a time and in order, and
// lists are fetched again only after the last one, or a card could jump back for a moment.

const changesOf = (key: ProjectPath) => ({ mutationKey: ["change", key], scope: { id: `change-${key}` } });
const isLastChange = (client: QueryClient, key: ProjectPath) => client.isMutating({ mutationKey: ["change", key] }) === 1;

function changeLists(client: QueryClient, key: ProjectPath, change: (pages: ItemPages, filters: Filters) => ItemPages) {
  for (const [queryKey, pages] of client.getQueriesData<ItemPages>({ queryKey: ["items", key] })) {
    if (pages) client.setQueryData(queryKey, change(pages, queryKey[2] as Filters));
  }
}

/** Remembers a project's lists and one item. Returns a function that puts them back. */
async function saveItems(client: QueryClient, key: ProjectPath, number: number) {
  const keys = [["items", key], ["item", key, number]];
  await Promise.all(keys.map((queryKey) => client.cancelQueries({ queryKey })));
  const saved = keys.flatMap((queryKey) => client.getQueriesData({ queryKey }));
  return () => {
    for (const [queryKey, data] of saved) client.setQueryData(queryKey, data);
  };
}

function loadedItem(client: QueryClient, key: ProjectPath, number: number): Item | undefined {
  for (const [, pages] of client.getQueriesData<ItemPages>({ queryKey: ["items", key] })) {
    const item = flatten(pages).find((i) => i.number === number);
    if (item) return item;
  }
  return client.getQueryData<ItemDetail>(["item", key, number]);
}

export function useCreateItem(key: ProjectPath) {
  const client = useQueryClient();
  const mutationKey = ["create", key];
  return useMutation({
    mutationKey,
    mutationFn: (body: NewItemFields) => api.createItem(key, body),
    onMutate: async (body) => {
      await client.cancelQueries({ queryKey: ["items", key] });
      const number = pendingNumber();
      const item: Item = {
        number, type: body.type, title: body.title.trim(), state: body.state ?? client.getQueryData<Project>(["project", key])?.states[0]?.id ?? "", fields: {}, priority: body.priority ?? 3,
        points: body.points ?? null, assignee_id: body.assignee_id ?? null, parent: body.parent ?? null,
        sprint_id: body.sprint_id ?? null, tags: body.tags ?? [], rank: Number.MAX_VALUE, rev: 0, attachment_count: 0,
        created_at: "", updated_at: "", child_count: 0,
      };
      changeLists(client, key, (pages, filters) => (matches(item, filters) ? insertByRank(pages, item) : pages));
      return { number };
    },
    onSuccess: (item, _body, { number }) => {
      settle(item.number, number);
      changeLists(client, key, (pages, filters) => applyEdit(removeItem(pages, item.number), item, filters, number));
    },
    onError: (error, _body, context) => {
      toast.error(error.message);
      if (context) changeLists(client, key, (pages) => removeItem(pages, context.number));
    },
    onSettled: () => {
      if (client.isMutating({ mutationKey }) === 1) refreshLists(client, key);
    },
  });
}

interface Edit {
  number: number;
  rev: number;
  changes: Partial<ItemFields>;
  /** The new parent, when `changes` sets one, so its title can be shown at once. */
  parentItem?: ItemDetail["parent_item"];
}

export function useUpdateItem(key: ProjectPath) {
  const client = useQueryClient();
  return useMutation({
    ...changesOf(key),
    mutationFn: ({ number, rev, changes }: Edit) => {
      // The revision is read when the edit is sent, so two quick edits do not conflict.
      const cached = client.getQueryData<ItemDetail>(["item", key, number]);
      return api.updateItem(key, number, { ...changes, rev: Math.max(cached?.rev ?? 0, rev) });
    },
    onMutate: async ({ number, changes, parentItem }) => {
      const undo = await saveItems(client, key, number);
      const item = loadedItem(client, key, number);
      client.setQueryData<ItemDetail>(["item", key, number], (old) =>
        old && { ...withChanges(old, changes), parent_item: "parent" in changes ? (parentItem ?? null) : old.parent_item },
      );
      if (item) changeLists(client, key, (pages, filters) => applyEdit(pages, withChanges(item, changes), filters));
      return undo;
    },
    onSuccess: (item) => {
      const last = isLastChange(client, key);
      // With more edits waiting, only the revision is taken over: the rest is older than
      // what is on screen.
      client.setQueryData<ItemDetail>(["item", key, item.number], (old) => (old && !last ? { ...old, rev: item.rev } : item));
    },
    onError: (error, _edit, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: (_item, error, { number }) => {
      client.invalidateQueries({ queryKey: ["activity", key, number] });
      if (!isLastChange(client, key)) return;
      // Other items may show this one as their parent. This one is fresh unless it failed.
      client.invalidateQueries({ queryKey: ["item", key], predicate: (q) => error !== null || q.queryKey[2] !== number });
      refreshLists(client, key);
    },
  });
}

interface Move extends Beside {
  item: Item;
  state: string;
  /** Filters of the list the item leaves and of the list it joins; often the same one. */
  from: Filters;
  to: Filters;
}

export function useMoveItem(key: ProjectPath) {
  const client = useQueryClient();
  return useMutation({
    ...changesOf(key),
    mutationFn: ({ item, state, before, after }: Move) => api.moveItem(key, item.number, { state, before, after }),
    onMutate: async ({ item, state, from, to, before, after }) => {
      const undo = await saveItems(client, key, item.number);
      const update = (filters: Filters, change: (pages: ItemPages) => ItemPages) =>
        client.setQueryData<ItemPages>(["items", key, filters], (pages) => pages && change(pages));
      update(from, (pages) => removeItem(pages, item.number));
      update(to, (pages) => insertItem(pages, { ...item, state }, { before, after }));
      client.setQueryData<ItemDetail>(["item", key, item.number], (old) => old && { ...old, state });
      return undo;
    },
    onSuccess: ({ number, rev, rank }) =>
      client.setQueryData<ItemDetail>(["item", key, number], (old) => old && { ...old, rev, rank }),
    onError: (error, _move, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: (_data, _error, { item }) => {
      client.invalidateQueries({ queryKey: ["activity", key, item.number] });
      if (!isLastChange(client, key)) return;
      client.invalidateQueries({ queryKey: ["item", key, item.number] });
      refreshLists(client, key);
    },
  });
}

export function useDeleteItem(key: ProjectPath) {
  const client = useQueryClient();
  return useMutation({
    ...changesOf(key),
    mutationFn: (number: number) => api.deleteItem(key, number),
    onMutate: async (number) => {
      const undo = await saveItems(client, key, number);
      changeLists(client, key, (pages) => removeItem(pages, number));
      return undo;
    },
    onSuccess: (_data, number) => {
      client.removeQueries({ queryKey: ["item", key, number] });
      toast.success(`${itemName(key, number)} deleted`);
    },
    onError: (error, _number, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => {
      if (!isLastChange(client, key)) return;
      client.invalidateQueries({ queryKey: ["item", key] });
      refreshLists(client, key);
    },
  });
}

/** A file as it is shown until the server has it. */
const waiting = (file: File, me: User): Attachment => ({
  id: pendingId(), name: file.name, size: file.size, is_image: false, comment_id: null, uploaded_by: me.name, created_at: new Date().toISOString(),
});

export function useAddComment(key: ProjectPath, number: number, me: User) {
  const client = useQueryClient();
  const queryKey = ["comments", key, number];
  type Comments = InfiniteData<Page<Comment>, string | null>;
  const changeFirst = (data: Comments, change: (items: Comment[]) => Comment[]) => ({
    ...data,
    pages: data.pages.map((page, i) => (i === 0 ? { ...page, items: change(page.items) } : page)),
  });
  return useMutation({
    mutationKey: queryKey,
    mutationFn: async ({ files, ...comment }: { body: string; mentions: string[]; files: File[] }) => {
      const sent: string[] = [];
      try {
        for (const file of files) sent.push((await uploadFile(key, number, file)).id);
        return await api.comment(key, number, { ...comment, attachments: sent });
      } catch (error) {
        // The comment comes back to be sent again, with all its files.
        await Promise.allSettled(sent.map((id) => api.deleteAttachment(key, id)));
        throw error;
      }
    },
    onMutate: async ({ body, mentions, files }) => {
      const id = pendingId();
      const comment = { id, author_id: me.id, author_name: me.name, body: body.trim(), mentions, attachments: files.map((file) => waiting(file, me)), created_at: new Date().toISOString() };
      await changeNow<Comments>(client, queryKey, (data) => changeFirst(data, (items) => [comment, ...items]));
      return { id };
    },
    onSuccess: (comment, _body, { id }) => {
      settle(comment.id, id);
      client.setQueryData<Comments>(queryKey, (data) => data && changeFirst(data, (items) => items.map((c) => (c.id === id ? comment : c))));
    },
    onError: (error, _body, context) => {
      toast.error(error.message);
      client.setQueryData<Comments>(queryKey, (data) => data && changeFirst(data, (items) => items.filter((c) => c.id !== context?.id)));
    },
    onSettled: () => {
      if (client.isMutating({ mutationKey: queryKey }) !== 1) return;
      for (const name of ["comments", "attachments", "activity"]) client.invalidateQueries({ queryKey: [name, key, number] });
    },
  });
}

export function useFollow(key: ProjectPath, number: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (following: boolean) => api.follow(key, number, following),
    onMutate: (following) => changeNow<ItemDetail>(client, ["item", key, number], (item) => ({ ...item, following })),
    onError: (error, _following, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
}
