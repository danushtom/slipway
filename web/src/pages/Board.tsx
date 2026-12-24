import { PaperclipIcon } from "lucide-react";
import { useState } from "react";
import type { DragEvent } from "react";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";
import type { Beside, Filters, Item, StateDef } from "../api";
import { useItems, useMoveItem, useProject } from "../data";
import { useGlide, useTitle } from "../hooks";
import { flatten } from "../lists";
import { CardSkeletons, LoadMore } from "../loading";
import { MoveMenu } from "../MoveMenu";
import { isPending, stableKey } from "../pending";
import { Count, ErrorText, KindIcon, PRIORITIES, Person, PriorityIcon, itemName, pointsLabel } from "../ui";
import { fieldsFor, showValue } from "../OwnFields";
import { StateIcon, canMove } from "../states";
import { FilterBar, ItemLink, useFilters } from "./FilterBar";

interface Target {
  state: string;
  /** Card the dragged one lands in front of; null means the end. */
  before: number | null;
}

/** The first card whose middle is below the pointer; the dragged card lands before it. */
function cardBelow(column: HTMLElement, y: number, dragging: number) {
  for (const card of column.querySelectorAll<HTMLElement>("[data-number]")) {
    const number = Number(card.dataset.number);
    const box = card.getBoundingClientRect();
    if (number !== dragging && y < box.top + box.height / 2) return number;
  }
  return null;
}

export function Board() {
  const { project } = useProject();
  const { filters } = useFilters();
  const [dragging, setDragging] = useState<Item | null>(null);
  const [target, setTarget] = useState<Target | null>(null);
  useTitle("Board", project.name);

  return (
    <>
      <h1 className="sr-only">Board</h1>
      <FilterBar />
      <div className="grid min-h-80 flex-1 gap-3 overflow-x-auto" style={{ gridTemplateColumns: `repeat(${project.states.length}, minmax(15.5rem, 1fr))` }}>
        {project.states.map((s) => (
          <Column
            key={s.id} column={s} filters={filters} dragging={dragging} target={target?.state === s.id ? target : null}
            onTarget={setTarget} onDragStart={setDragging} onDragEnd={() => { setDragging(null); setTarget(null); }}
          />
        ))}
      </div>
    </>
  );
}

function Column(props: {
  column: StateDef;
  filters: Filters;
  dragging: Item | null;
  target: Target | null;
  onTarget: (target: Target) => void;
  onDragStart: (item: Item) => void;
  onDragEnd: () => void;
}) {
  const { column: { id, name: label, limit }, filters, dragging, target } = props;
  const { project, path, canEdit } = useProject();
  const query = useItems(path, { ...filters, state: id });
  const move = useMoveItem(path);
  const cards = flatten(query.data);
  const list = useGlide<HTMLOListElement>();
  const members = new Map(project.members.map((m) => [m.id, m]));
  const totals = query.data?.pages[0];

  const moveTo = (item: Item, state: string, beside: Beside) =>
    move.mutate({ item, state, ...beside, from: { ...filters, state: item.state }, to: { ...filters, state } });

  // Columns the workflow doesn't allow turn the card away and fade while it is dragged.
  const refused = !!dragging && !canMove(project.states, dragging.state, id);
  const over = !!limit && (totals?.total ?? 0) > limit;

  /** Runs on dragenter as well as dragover: a quick drop can land between the two. */
  function accept(event: DragEvent<HTMLElement>) {
    if (!dragging || refused) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    const before = cardBelow(event.currentTarget, event.clientY, dragging.number);
    if (!target || target.before !== before) props.onTarget({ state: id, before });
  }

  function drop(event: DragEvent<HTMLElement>) {
    if (!dragging || refused) return;
    event.preventDefault();
    const before = cardBelow(event.currentTarget, event.clientY, dragging.number);
    const at = cards.findIndex((c) => c.number === dragging.number);
    const unmoved = at >= 0 && (cards[at + 1]?.number ?? null) === before;
    const last = cards.findLast((c) => c.number !== dragging.number);
    // At the end means after the last card on screen, as more may still be loading below it.
    if (!unmoved) moveTo(dragging, id, before !== null ? { before } : last ? { after: last.number } : {});
    props.onDragEnd();
  }

  return (
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- MoveMenu does the same without dragging
    <section
      aria-label={label} aria-busy={query.isPending}
      className={cn("flex min-h-0 flex-col rounded-xl border bg-muted/40 transition-[background-color,border-color,box-shadow] duration-200", target && "border-primary/50 bg-primary/5 shadow-inner", refused && "opacity-50")}
      onDragEnter={accept} onDragOver={accept} onDrop={drop}
    >
      <h2 className="flex items-center gap-2 px-3 py-2.5 text-sm font-medium">
        <StateIcon state={props.column} />
        {label}
        {totals && <Count value={limit ? `${totals.total} of ${limit}` : totals.total} className={cn("font-normal text-muted-foreground", over && "rounded-full bg-red-100 px-2 font-medium text-red-800")} />}
        {over && <span className="sr-only">Over its limit</span>}
        {!!totals?.points && <Count value={pointsLabel(totals.points)} className="ml-auto font-normal text-muted-foreground" />}
      </h2>
      <div className="relative min-h-0 flex-1 overflow-y-auto px-2 pt-1 pb-3">
        {query.isPending && <CardSkeletons />}
        {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
        {query.data && <ol ref={list} className="space-y-2">
          {cards.map((item, index) => {
            const saved = canEdit && !isPending(item.number);
            const name = itemName(path, item.number);
            return (
            // oxlint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- as above
            <li
              key={stableKey(item.number)} data-number={item.number} draggable={saved}
              className={cn(
                "group/item relative rounded-lg border bg-card text-sm shadow-xs transition-[border-color,box-shadow,translate,scale,opacity] duration-150 hover:-translate-y-0.5 hover:border-foreground/20 hover:shadow-md",
                saved && "cursor-grab active:cursor-grabbing",
                isPending(item.number) && "opacity-60",
                item.number === dragging?.number && "scale-[0.98] border-dashed opacity-40",
                target?.before === item.number && "before:absolute before:inset-x-0 before:-top-1.5 before:h-0.5 before:rounded-full before:bg-primary",
              )}
              onDragStart={(e) => {
                e.dataTransfer.effectAllowed = "move";
                e.dataTransfer.setData("text/plain", name);
                props.onDragStart(item);
              }}
              onDragEnd={props.onDragEnd}
            >
              <ItemLink number={item.number} className="grid cursor-[inherit] gap-1 rounded-md px-3 pt-2.5 pb-2">
                <span className="flex items-center gap-1.5 text-xs text-muted-foreground"><KindIcon kind={item.type} /> {name}</span>
                <span className="break-words">{item.title}</span>
              </ItemLink>
              {saved && (
                <MoveMenu
                  className="absolute top-1.5 right-1.5" withStates name={name} item={item}
                  previous={cards[index - 1]} next={cards[index + 1]} onMove={(state, beside) => moveTo(item, state, beside)}
                />
              )}
              <div className="flex flex-wrap items-center gap-1.5 px-3 pb-2.5 text-xs text-muted-foreground empty:hidden">
                {item.priority <= 2 && <span className={cn("inline-flex items-center gap-0.5 font-medium [&_svg]:size-3.5", PRIORITIES[item.priority - 1]?.color)}><PriorityIcon priority={item.priority} />{PRIORITIES[item.priority - 1]?.label}</span>}
                {fieldsFor(project.fields, item).filter((f) => f.on_card).map((f) => {
                  const value = showValue(f, item.fields[f.id]);
                  return value && <Badge key={f.id} variant="secondary" className="font-normal">{f.name}: {value}</Badge>;
                })}
                {item.tags.map((t) => <Badge key={t} variant="outline" className="font-normal text-muted-foreground">{t}</Badge>)}
                {item.points !== null && <span>{pointsLabel(item.points)}</span>}
                {item.attachment_count > 0 && <span className="inline-flex items-center gap-0.5"><PaperclipIcon className="size-3" aria-hidden="true" />{item.attachment_count}<span className="sr-only"> files</span></span>}
                {item.assignee_id && <span className="ml-auto"><Person person={members.get(item.assignee_id) ?? null} /></span>}
              </div>
            </li>
            );
          })}
        </ol>}
        {target && target.before === null && <div className="mt-2 h-0.5 animate-in rounded-full bg-primary duration-150 fade-in-0 zoom-in-50" aria-hidden="true" />}
        {query.data && cards.length === 0 && !target && <p className="px-1 text-sm text-muted-foreground">Nothing here</p>}
        <LoadMore query={query} skeleton={<div className="pt-2"><CardSkeletons count={2} /></div>} />
      </div>
    </section>
  );
}
