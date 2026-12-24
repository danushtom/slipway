import { ChevronRightIcon } from "lucide-react";
import { useState } from "react";
import type { DragEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { cn } from "@/lib/utils";
import type { Beside, Filters, Item, ProjectPath } from "../api";
import { useItems, useMoveItem, useProject, useUpdateItem } from "../data";
import { useTitle } from "../hooks";
import { flatten } from "../lists";
import { LoadMore, RowSkeletons } from "../loading";
import { MoveMenu } from "../MoveMenu";
import { isPending, stableKey } from "../pending";
import { SearchSelect, sprintOptions } from "../SearchSelect";
import { Empty, ErrorText, KindIcon, Person, itemName } from "../ui";
import { StateBadge } from "../states";
import { FilterBar, ItemLink, useFilters } from "./FilterBar";

const COLUMNS = 7;

interface Drag {
  item: Item;
  /** Items reorder within the list they belong to; the parent is changed in the item. */
  list: string;
}

/** Remembers which items are open, per project, in this browser. */
function useOpenItems(key: ProjectPath) {
  const name = `slipway:open:${key}`;
  const [open, setOpen] = useState<ReadonlySet<number>>(() => {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(name) ?? "[]");
      return new Set(Array.isArray(saved) ? saved.filter(Number.isInteger) : []);
    } catch {
      return new Set();
    }
  });
  function toggle(number: number) {
    const next = new Set(open);
    if (!next.delete(number)) next.add(number);
    setOpen(next);
    try {
      localStorage.setItem(name, JSON.stringify([...next]));
    } catch {
      // Storage can be full or switched off; the list still works without it.
    }
  }
  return { open, toggle };
}

/** Shows items as a tree that loads as it is opened. With filters on it shows the matches as
 *  a plain list instead, since a match can sit under an item that does not match. */
export function Backlog() {
  const { project, path } = useProject();
  const { filters, active } = useFilters();
  const items = useOpenItems(path);
  const [drag, setDrag] = useState<Drag | null>(null);
  useTitle("Backlog", project.name);

  return (
    <>
      <h1 className="sr-only">Backlog</h1>
      <FilterBar />
      <div className="shrink-0 rounded-lg border">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>ID</TableHead><TableHead>Title</TableHead><TableHead>State</TableHead>
              <TableHead>Assignee</TableHead><TableHead className="text-right">Points</TableHead><TableHead>Sprint</TableHead>
              <TableHead className="w-10"><span className="sr-only">Move</span></TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <Branch filters={active ? filters : { parent: "none" }} tree={active ? null : items} depth={0} drag={drag} onDrag={setDrag} />
          </TableBody>
        </Table>
      </div>
    </>
  );
}

function Branch(props: {
  filters: Filters;
  tree: ReturnType<typeof useOpenItems> | null;
  depth: number;
  drag: Drag | null;
  onDrag: (drag: Drag | null) => void;
}) {
  const { filters, tree, depth, drag, onDrag } = props;
  const { project, path, sprints, canEdit } = useProject();
  const query = useItems(path, filters);
  const move = useMoveItem(path);
  const update = useUpdateItem(path);
  const [over, setOver] = useState<{ number: number; side: "before" | "after" } | null>(null);
  const items = flatten(query.data);
  const members = new Map(project.members.map((m) => [m.id, m]));
  const list = JSON.stringify(filters);
  const mine = drag?.list === list ? drag.item : null;

  const moveTo = (item: Item, beside: Beside) => move.mutate({ item, state: item.state, ...beside, from: filters, to: filters });

  function sideOf(event: DragEvent<HTMLElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    return event.clientY < box.top + box.height / 2 ? "before" : "after";
  }

  if (query.isPending) return <RowSkeletons count={depth ? 2 : 6} />;
  if (query.isError && !query.data) {
    return <TableRow><TableCell colSpan={COLUMNS}><ErrorText>{query.error.message}</ErrorText></TableCell></TableRow>;
  }
  if (items.length === 0 && depth === 0) {
    return (
      <TableRow className="hover:bg-transparent">
        <TableCell colSpan={COLUMNS} className="p-3">
          <Empty>{tree ? "The backlog is empty. Add the first item to get going." : "No items match these filters."}</Empty>
        </TableCell>
      </TableRow>
    );
  }
  return (
    <>
      {items.flatMap((item, index) => {
        const name = itemName(path, item.number);
        const saved = canEdit && !isPending(item.number);
        const isOpen = !!tree && !!item.child_count && tree.open.has(item.number);
        const accepts = mine !== null && mine.number !== item.number;
        // Runs on dragenter as well as dragover: a quick drop can land between the two.
        const accept = (e: DragEvent<HTMLElement>) => {
          if (!accepts) return;
          e.preventDefault();
          e.dataTransfer.dropEffect = "move";
          const side = sideOf(e);
          if (over?.number !== item.number || over.side !== side) setOver({ number: item.number, side });
        };
        const row = (
          <TableRow
            key={stableKey(item.number)} draggable={saved}
            className={cn(
              "group/item animate-in duration-200 fade-in-0 has-aria-expanded:bg-transparent hover:bg-muted/50",
              isPending(item.number) && "opacity-60",
              item.number === mine?.number && "opacity-40",
              accepts && over?.number === item.number && (over.side === "before" ? "shadow-[inset_0_2px_var(--primary)]" : "shadow-[inset_0_-2px_var(--primary)]"),
            )}
            onDragStart={(e) => {
              e.dataTransfer.effectAllowed = "move";
              e.dataTransfer.setData("text/plain", name);
              onDrag({ item, list });
            }}
            onDragEnter={accept}
            onDragOver={accept}
            onDragEnd={() => { onDrag(null); setOver(null); }}
            onDrop={(e) => {
              if (!accepts) return;
              e.preventDefault();
              moveTo(mine, sideOf(e) === "before" ? { before: item.number } : { after: item.number });
              onDrag(null);
              setOver(null);
            }}
          >
            <TableCell className="text-muted-foreground">{name}</TableCell>
            <TableCell className="w-1/2 min-w-72 whitespace-normal">
              <span className="flex items-center gap-2" style={{ paddingInlineStart: `${depth * 1.25}rem` }}>
                {tree && item.child_count ? (
                  <Button variant="ghost" size="icon-xs" className="aria-expanded:bg-transparent" aria-expanded={isOpen} aria-label={`Items under ${item.title}`} onClick={() => tree.toggle(item.number)}>
                    <ChevronRightIcon className={cn("transition-transform duration-150", isOpen && "rotate-90")} />
                  </Button>
                ) : tree && <span className="size-6 shrink-0" />}
                <KindIcon kind={item.type} />
                <ItemLink number={item.number} className="min-w-0 break-words hover:underline">{item.title}</ItemLink>
                {item.tags.map((t) => <Badge key={t} variant="outline" className="font-normal text-muted-foreground">{t}</Badge>)}
              </span>
            </TableCell>
            <TableCell><StateBadge id={item.state} /></TableCell>
            <TableCell>{item.assignee_id && <Person person={members.get(item.assignee_id) ?? null} />}</TableCell>
            <TableCell className="text-right tabular-nums">{item.points}</TableCell>
            <TableCell>
              <SearchSelect
                size="sm" growing className="w-36" label={`Sprint for ${name}`} disabled={!saved} value={item.sprint_id ?? ""}
                options={[{ value: "", label: "Backlog" }, ...sprintOptions(sprints)]}
                onChange={(id) => update.mutate({ number: item.number, rev: item.rev, changes: { sprint_id: id || null } })}
              />
            </TableCell>
            <TableCell>
              {saved && <MoveMenu name={name} item={item} previous={items[index - 1]} next={items[index + 1]} onMove={(_state, beside) => moveTo(item, beside)} />}
            </TableCell>
          </TableRow>
        );
        if (!isOpen) return [row];
        return [row, <Branch key={`under-${item.number}`} {...props} filters={{ parent: String(item.number) }} depth={depth + 1} />];
      })}
      {query.hasNextPage && (query.isFetchingNextPage ? <RowSkeletons count={3} /> : (
        <TableRow className="hover:bg-transparent"><TableCell colSpan={COLUMNS}><LoadMore query={query} skeleton={null} /></TableCell></TableRow>
      ))}
    </>
  );
}
