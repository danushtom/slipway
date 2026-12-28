import { useState } from "react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import type { Kind } from "./api";
import { KindIcon } from "./ui";

export interface SuggestedItem { type: Kind; title: string; why: string }

/** Items that the AI suggests, to choose from and to change. Only what somebody chooses is added.
 *  `none` is said in place of an empty list. */
export function SuggestedItems<T extends SuggestedItem>({ items, none, below, extra, onAdd, onClose }: { items: T[]; none?: ReactNode; below?: ReactNode; /** What else there is to say about one. */ extra?: (item: T) => ReactNode; onAdd: (chosen: T[]) => Promise<unknown>; onClose: () => void }) {
  const [list, setList] = useState(() => items.map((item) => ({ item, on: true })));
  const [adding, setAdding] = useState(false);
  const put = (at: number, next: { on?: boolean; title?: string }) => setList((old) => old.map((one, i) => (i === at ? { on: next.on ?? one.on, item: { ...one.item, title: next.title ?? one.item.title } } : one)));
  const chosen = list.filter((one) => one.on && one.item.title.trim()).map((one) => one.item);
  async function add() {
    setAdding(true);
    try {
      await onAdd(chosen);
      toast.success(chosen.length === 1 ? "One item is added" : `${chosen.length} items are added`);
      onClose();
    } catch {
      // What went wrong is said where items are made. The list stays, so that nothing is lost.
    } finally { setAdding(false); }
  }
  return (
    <div role="group" aria-label="Suggested items" className="grid animate-in gap-3 duration-200 fade-in-0 slide-in-from-top-1">
      {list.length === 0 && none}
      {list.length > 0 && (
        <ul className="grid gap-2">
          {list.map(({ item, on }, at) => (
            <li key={at} className="flex items-start gap-2">
              <input type="checkbox" className="mt-2.5 size-4 shrink-0 accent-primary" aria-label={`Add ${item.title}`} checked={on} onChange={(e) => put(at, { on: e.target.checked })} />
              <span className="mt-1.5"><KindIcon kind={item.type} /></span>
              <span className="min-w-0 flex-1">
                <Input aria-label={`Title of suggestion ${at + 1}`} maxLength={200} value={item.title} disabled={!on} onChange={(e) => put(at, { title: e.target.value })} />
                <span className="mt-0.5 block px-1 text-xs text-muted-foreground">{extra?.(item)}{item.why}</span>
              </span>
            </li>
          ))}
        </ul>
      )}
      {below}
      <div className="flex flex-wrap gap-2">
        {list.length > 0 && <Button size="sm" pending={adding} disabled={chosen.length === 0} onClick={() => void add()}>{chosen.length === 1 ? "Add this one" : `Add these ${chosen.length}`}</Button>}
        <Button size="sm" variant="ghost" disabled={adding} onClick={onClose}>{list.length > 0 ? "Not now" : "Close"}</Button>
      </div>
    </div>
  );
}
