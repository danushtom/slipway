import type { InfiniteData } from "@tanstack/react-query";
import type { Beside, Filters, Item, ItemFields, ItemPage } from "./api";

export type ItemPages = InfiniteData<ItemPage, string | null>;

/** All loaded items in order. An item that moved between two page loads can arrive twice. */
export function flatten(data: ItemPages | undefined): Item[] {
  const items = new Map<number, Item>();
  for (const page of data?.pages ?? []) for (const item of page.items) items.set(item.number, item);
  return [...items.values()];
}

/** An item as it will look after an edit. */
export function withChanges<T extends Item>(item: T, changes: Partial<ItemFields>): T {
  const { fields, ...rest } = changes;
  const own = Object.entries({ ...item.fields, ...fields }).filter(([, value]) => value !== null);
  return { ...item, ...rest, fields: Object.fromEntries(own) as Item["fields"] };
}

/** Whether a list with these filters should show the item. Mirrors the server's rules. */
export function matches(item: Item, filters: Filters) {
  const same = (wanted: string | undefined, actual: string | number | null) =>
    !wanted || (wanted === "none" ? actual === null : String(actual) === wanted);
  const q = filters.q?.trim().toLowerCase();
  const number = q?.split(/[#-]/).at(-1);
  return (
    same(filters.state, item.state) &&
    same(filters.assignee, item.assignee_id) &&
    same(filters.sprint, item.sprint_id) &&
    same(filters.parent, item.parent) &&
    (!filters.type || filters.type.split(",").includes(item.type)) &&
    (!q || item.title.toLowerCase().includes(q) || String(item.number) === number)
  );
}

function adjustTotals(data: ItemPages, count: number, points: number): ItemPages {
  const pages = data.pages.map((page) =>
    page.total === undefined ? page : { ...page, total: page.total + count, points: (page.points ?? 0) + points },
  );
  return { ...data, pages };
}

export function removeItem(data: ItemPages, number: number): ItemPages {
  const item = flatten(data).find((i) => i.number === number);
  if (!item) return data;
  const pages = data.pages.map((page) => ({ ...page, items: page.items.filter((i) => i.number !== number) }));
  return adjustTotals({ ...data, pages }, -1, -(item.points ?? 0));
}

/** Puts an item beside its new neighbour, or last when that one is not loaded. */
export function insertItem(data: ItemPages, item: Item, { before, after }: Beside): ItemPages {
  const isNeighbour = (i: Item) => i.number === (before ?? after);
  const found = data.pages.findIndex((page) => page.items.some(isNeighbour));
  const target = found < 0 ? data.pages.length - 1 : found;
  const pages = data.pages.map((page, index) => {
    if (index !== target) return page;
    const at = page.items.findIndex(isNeighbour);
    const position = at < 0 ? page.items.length : before === undefined ? at + 1 : at;
    return { ...page, items: page.items.toSpliced(position, 0, item) };
  });
  return adjustTotals({ ...data, pages }, 1, item.points ?? 0);
}

/** Puts an item where its rank says. When that is past the loaded pages it is only counted;
 *  it will arrive with its own page. */
export function insertByRank(data: ItemPages, item: Item): ItemPages {
  const next = flatten(data).find((i) => i.rank > item.rank || (i.rank === item.rank && i.number > item.number));
  if (next) return insertItem(data, item, { before: next.number });
  return data.pages.at(-1)?.next ? adjustTotals(data, 1, item.points ?? 0) : insertItem(data, item, {});
}

/** Shows an edited item in a list: in place, newly added, or gone if it no longer belongs.
 *  `number` is what the item is listed under now, when that differs. */
export function applyEdit(data: ItemPages, item: Item, filters: Filters, number = item.number): ItemPages {
  const old = flatten(data).find((i) => i.number === number);
  if (!matches(item, filters)) return old ? removeItem(data, number) : data;
  if (!old) return insertByRank(data, item);
  const merged = { ...item, child_count: item.child_count ?? old.child_count };
  const pages = data.pages.map((page) => ({ ...page, items: page.items.map((i) => (i.number === number ? merged : i)) }));
  return adjustTotals({ ...data, pages }, 0, (item.points ?? 0) - (old.points ?? 0));
}
