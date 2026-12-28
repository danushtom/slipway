import { SparklesIcon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { useAi } from "./ai/api";
import { useDraft } from "./ai/Write";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import type { Kind } from "./api";
import { ErrorText, KindIcon } from "./ui";

interface Suggested { type: Kind; title: string; why: string }

/** Suggests what an item could be split into. Only what somebody chooses is added. */
export function SplitUp({ org, item, kinds, onAdd }: { org: string; item: string; kinds: Kind[]; onAdd: (chosen: Suggested[]) => Promise<unknown> }) {
  const { has } = useAi(org);
  const { busy, wrong, draft, clear } = useDraft(org);
  const [found, setFound] = useState<{ items: (Suggested & { on: boolean })[]; ask: string[] } | null>(null);
  const [adding, setAdding] = useState(false);
  if (!has("split")) return null;
  async function suggest() {
    const made = await draft<{ items: Suggested[]; ask: string[] }>("split", { item, kinds });
    if (made) setFound({ ...made, items: made.items.map((one) => ({ ...one, on: true })) });
  }
  const put = (at: number, next: Partial<Suggested & { on: boolean }>) => setFound((old) => old && { ...old, items: old.items.map((one, i) => (i === at ? { ...one, ...next } : one)) });
  const close = () => { setFound(null); clear(); };
  const chosen = found?.items.filter((one) => one.on && one.title.trim()) ?? [];
  async function add() {
    setAdding(true);
    try {
      await onAdd(chosen);
      toast.success(chosen.length === 1 ? "One item is added" : `${chosen.length} items are added`);
      close();
    } catch {
      // What went wrong is said where items are made. The list stays, so that nothing is lost.
    } finally { setAdding(false); }
  }
  if (!found) return <div className="mt-2"><Button variant="ghost" size="sm" className="text-primary hover:text-primary" pending={busy} onClick={() => void suggest()}><SparklesIcon /> Suggest how to split it</Button>{wrong && <ErrorText>{wrong}</ErrorText>}</div>;
  return (
    <div role="group" aria-label="Suggested items" className="mt-2 grid animate-in gap-3 rounded-lg border border-primary/30 bg-primary/3 p-3 duration-200 fade-in-0 slide-in-from-top-1">
      {found.items.length > 0 && (
        <ul className="grid gap-2">
          {found.items.map((one, at) => (
            <li key={at} className="flex items-start gap-2">
              <input type="checkbox" className="mt-2.5 size-4 shrink-0 accent-primary" aria-label={`Add ${one.title}`} checked={one.on} onChange={(e) => put(at, { on: e.target.checked })} />
              <span className="mt-1.5"><KindIcon kind={one.type} /></span>
              <span className="min-w-0 flex-1"><Input aria-label={`Title of suggestion ${at + 1}`} maxLength={200} value={one.title} disabled={!one.on} onChange={(e) => put(at, { title: e.target.value })} /><span className="mt-0.5 block px-1 text-xs text-muted-foreground">{one.why}</span></span>
            </li>
          ))}
        </ul>
      )}
      {found.ask.length > 0 && <div><p className="font-medium">{found.items.length ? "To decide first" : "Nothing to split yet"}</p><ul className="list-disc pl-5 text-muted-foreground">{found.ask.map((one) => <li key={one}>{one}</li>)}</ul></div>}
      <div className="flex flex-wrap gap-2">
        {found.items.length > 0 && <Button size="sm" pending={adding} disabled={chosen.length === 0} onClick={() => void add()}>{chosen.length === 1 ? "Add this one" : `Add these ${chosen.length}`}</Button>}
        <Button size="sm" variant="ghost" disabled={adding} onClick={close}>{found.items.length ? "Not now" : "Close"}</Button>
      </div>
    </div>
  );
}
