import { SparklesIcon } from "lucide-react";
import { useState } from "react";
import { useAi } from "./ai/api";
import { useDraft } from "./ai/Write";
import { Button } from "./components/ui/button";
import type { Kind } from "./api";
import { SuggestedItems } from "./Suggested";
import type { SuggestedItem } from "./Suggested";
import { ErrorText } from "./ui";

/** Suggests what an item could be split into. */
export function SplitUp({ org, item, kinds, onAdd }: { org: string; item: string; kinds: Kind[]; onAdd: (chosen: SuggestedItem[]) => Promise<unknown> }) {
  const { has } = useAi(org);
  const { busy, wrong, draft, clear } = useDraft(org);
  const [found, setFound] = useState<{ items: SuggestedItem[]; ask: string[] } | null>(null);
  if (!has("split")) return null;
  if (!found) {
    const suggest = async () => setFound(await draft<{ items: SuggestedItem[]; ask: string[] }>("split", { item, kinds }));
    return <div className="mt-2"><Button variant="ghost" size="sm" className="text-primary hover:text-primary" pending={busy} onClick={() => void suggest()}><SparklesIcon /> Suggest how to split it</Button>{wrong && <ErrorText>{wrong}</ErrorText>}</div>;
  }
  return (
    <div className="mt-2 rounded-lg border border-primary/30 bg-primary/3 p-3">
      <SuggestedItems
        items={found.items} onAdd={onAdd} onClose={() => { setFound(null); clear(); }}
        below={found.ask.length > 0 && <div><p className="font-medium">{found.items.length ? "To decide first" : "Nothing to split yet"}</p><ul className="list-disc pl-5 text-muted-foreground">{found.ask.map((one) => <li key={one}>{one}</li>)}</ul></div>}
      />
    </div>
  );
}
