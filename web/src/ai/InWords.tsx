import { CheckIcon, CopyIcon, SparklesIcon } from "lucide-react";
import { useState } from "react";
import { Button } from "../components/ui/button";
import { Input } from "../components/ui/input";
import { cn } from "../lib/utils";
import { ErrorText } from "../ui";
import { Answer } from "./Answer";
import { useAi } from "./api";
import { useDraft } from "./Write";

/** A box that says in words what a page of figures means, once somebody asks for it. With `ask`,
 *  they can add what they want, and take the answer along. */
export function InWords({ org, part, kind, about, title, hint, action, ask, className }: { org: string; part: string; kind: string; about: Record<string, unknown>; title: string; hint: string; action: string; ask?: string; className?: string }) {
  const { has } = useAi(org);
  const { text, busy, wrong, draft } = useDraft(org);
  // What was said belongs to what was on the page then.
  const now = JSON.stringify(about);
  const [of, setOf] = useState(now);
  const [note, setNote] = useState("");
  const [copied, setCopied] = useState(false);
  if (!has(part)) return null;
  const said = of === now && text;
  return (
    <section aria-label={title} className={cn("no-print grid gap-2.5 rounded-xl border bg-card p-4 text-sm shadow-xs", className)}>
      <h3 className="flex items-center gap-2 font-semibold"><SparklesIcon className="size-4 text-primary" aria-hidden="true" /> {title}</h3>
      <div aria-live="polite" aria-busy={busy}>{said ? <Answer>{said}</Answer> : <p className="text-muted-foreground">{hint}</p>}</div>
      {wrong && of === now && <ErrorText>{wrong}</ErrorText>}
      <form className="flex flex-wrap items-center gap-2" onSubmit={(e) => { e.preventDefault(); setOf(now); setCopied(false); void draft(kind, about, note); }}>
        {ask && <Input value={note} onChange={(e) => setNote(e.target.value)} maxLength={2000} aria-label="What you want" placeholder={ask} className="min-w-60 flex-1" />}
        <Button type="submit" variant="outline" size="sm" pending={busy}>{said ? "Again" : action}</Button>
        {ask && said && !busy && <Button type="button" variant="ghost" size="sm" onClick={() => navigator.clipboard.writeText(text).then(() => setCopied(true), () => {})}>{copied ? <CheckIcon /> : <CopyIcon />} {copied ? "Copied" : "Copy"}</Button>}
      </form>
    </section>
  );
}
