import { useQuery } from "@tanstack/react-query";
import { EyeIcon, SparklesIcon, TriangleAlertIcon } from "lucide-react";
import { Link } from "react-router";
import { Button } from "../components/ui/button";
import { cn } from "../lib/utils";
import { aiApi, useAi } from "./api";
import { askAssistant } from "./store";

/** Days such as 2026-03-31 the way people write them. */
const inWords = (text: string) => text.replace(/\b\d{4}-\d{2}-\d{2}\b/g, (day) => new Date(`${day}T12:00`).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" }));

/** What looks unusual and is worth a look. It finds these by plain rules, so it is there without AI
 *  too; with the assistant one can ask about each. Nothing at all when nothing stands out. */
export function Watch({ org, className }: { org: string; className?: string }) {
  const found = useQuery({ queryKey: ["watch", org], queryFn: () => aiApi.watch(org), staleTime: 5 * 60_000 }).data;
  const { has } = useAi(org);
  if (!found?.length) return null;
  return (
    <section aria-label="Worth a look" className={cn("animate-in rounded-xl border bg-card p-4 text-sm shadow-xs duration-300 fade-in-0", className)}>
      <h2 className="mb-1 flex items-center gap-2 font-semibold"><EyeIcon className="size-4 text-primary" aria-hidden="true" /> Worth a look</h2>
      <ul className="divide-y">
        {found.map((one, i) => (
          <li key={one.title} className="group flex animate-in flex-wrap items-center gap-x-3 gap-y-1 fill-mode-backwards py-2.5 duration-300 fade-in-0 slide-in-from-bottom-1" style={{ animationDelay: `${i * 40}ms` }}>
            <TriangleAlertIcon className={cn("size-4 shrink-0", one.level === "alarm" ? "text-red-600" : "text-amber-500")} aria-label={one.level === "alarm" ? "Probably wrong" : "Unusual"} />
            <Link to={`/o/${org}/${one.to}`} className="min-w-0 flex-1 basis-60 rounded-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
              <span className="block font-medium transition-colors group-hover:text-primary">{inWords(one.title)}</span><span className="block text-muted-foreground">{inWords(one.why)}</span>
            </Link>
            {has("assistant") && <Button variant="ghost" size="sm" className="text-primary hover:text-primary" onClick={() => askAssistant(one.ask)}><SparklesIcon /> Ask about it</Button>}
          </li>
        ))}
      </ul>
    </section>
  );
}
