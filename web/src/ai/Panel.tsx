import { SparklesIcon } from "lucide-react";
import { Suspense, lazy, useEffect } from "react";
import { Button } from "../components/ui/button";
import { cn } from "../lib/utils";
import { LineSkeletons } from "../loading";
import { useAi } from "./api";
import { toggleAssistant, usePanel } from "./store";

const Talk = lazy(async () => ({ default: (await import("./Assistant")).Talk }));

/** Opens the assistant. Only there where the company has it. */
export function AssistantButton({ org }: { org: string }) {
  const { has } = useAi(org);
  const { open } = usePanel();
  const there = has("assistant");
  useEffect(() => {
    if (!there) return;
    const press = (event: globalThis.KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "j") {
        event.preventDefault();
        toggleAssistant();
      }
    };
    window.addEventListener("keydown", press);
    return () => window.removeEventListener("keydown", press);
  }, [there]);
  if (!there) return null;
  return (
    <Button variant="outline" size="sm" aria-expanded={open} title="Ask the assistant (Ctrl+J)" onClick={toggleAssistant} className={cn("rounded-full transition-colors", open && "border-primary/40 bg-primary/10 text-primary")}>
      <SparklesIcon className="text-primary" /> <span className="max-sm:sr-only">Ask</span>
    </Button>
  );
}

/** The panel beside the pages. It stays while people move about, so that they can open what an
 *  answer links to and go on asking. */
export function AssistantPanel({ org }: { org: string }) {
  const { has } = useAi(org);
  const { open } = usePanel();
  if (!open || !has("assistant")) return null;
  return (
    <aside aria-label="Assistant" className="no-print flex w-[26rem] shrink-0 animate-in flex-col border-l bg-background text-sm duration-200 ease-out fade-in-0 slide-in-from-right-6 max-xl:fixed max-xl:inset-y-0 max-xl:right-0 max-xl:z-40 max-xl:shadow-2xl max-sm:w-full">
      <Suspense fallback={<div className="p-4"><LineSkeletons count={4} /></div>}><Talk key={org} org={org} /></Suspense>
    </aside>
  );
}
