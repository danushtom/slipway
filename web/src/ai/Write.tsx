import { SparklesIcon, Undo2Icon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { Button } from "../components/ui/button";
import { NativeSelect } from "../components/ui/native-select";
import { Popover, PopoverContent, PopoverTrigger } from "../components/ui/popover";
import { Textarea } from "../components/ui/textarea";
import { focusFirst } from "../hooks";
import { cn } from "../lib/utils";
import { ErrorText } from "../ui";
import { listen, useAi } from "./api";

const WAYS = [["clearer", "Clearer"], ["shorter", "Shorter"], ["friendlier", "Friendlier"], ["formal", "More formal"]] as const;
const LANGUAGES = ["English", "Hindi", "Tamil", "Telugu", "Kannada", "Malayalam", "Marathi", "Bengali", "Gujarati", "Punjabi", "Urdu", "Arabic", "French", "German", "Spanish"];

/** Asks for a draft and collects it while it comes. */
export function useDraft(org: string) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState<string | null>(null);
  const stop = useRef<AbortController | null>(null);
  useEffect(() => () => stop.current?.abort(), []);
  /** Gives back the text, or the fields if that is what was asked for. Nothing if it went wrong. */
  async function draft<T = string>(kind: string, about: unknown, note = ""): Promise<T | null> {
    stop.current?.abort();
    const control = new AbortController();
    stop.current = control;
    setText(""); setWrong(null); setBusy(true);
    let words = "";
    let fields: unknown;
    let failed = false;
    try {
      await listen(`/orgs/${org}/ai/draft`, { kind, about, note }, control.signal, (news) => {
        if (news.type === "text") { words += news.text; setText(words); }
        else if (news.type === "fields") fields = news.fields;
        else if (news.type === "wrong") { failed = true; setWrong(news.error); }
      });
    } catch (error) {
      failed = true;
      setWrong(error instanceof Error ? error.message : "That did not work.");
    }
    if (stop.current !== control) return null;
    setBusy(false);
    return failed || control.signal.aborted ? null : ((fields ?? words.trim()) as T);
  }
  return { text, busy, wrong, draft, stop: () => { stop.current?.abort(); setBusy(false); }, clear: () => { setText(""); setWrong(null); } };
}

/** A button beside a field that writes its text, or changes the one that is there. The person sees
 *  the draft first and decides whether to use it. */
export function WriteButton({ org, part = "writing", kind, about, current, onUse, label = "Write with AI", hint, className }: {
  org: string;
  /** The part that a company can turn off. */
  part?: string;
  /** What to write. Without it the button only changes texts that are there. */
  kind?: string;
  about?: () => unknown;
  /** The text in the field now. */
  current?: string;
  onUse: (text: string) => void;
  label?: string;
  /** What could be added in the person's own words. */
  hint?: string;
  className?: string;
}) {
  const { has } = useAi(org);
  const [open, setOpen] = useState(false);
  const [note, setNote] = useState("");
  const { text, busy, wrong, draft, stop, clear } = useDraft(org);
  const change = !!current?.trim() && has("writing");
  if (!(kind ? has(part) || change : change)) return null;
  const write = () => void draft(kind!, about?.(), note);
  const rewrite = (way: string, language?: string) => void draft("rewrite", { text: current, way, language }, note);
  return (
    <Popover open={open} onOpenChange={(now) => { setOpen(now); if (!now) { stop(); clear(); setNote(""); } }}>
      <PopoverTrigger asChild><Button type="button" variant="ghost" size="sm" className={cn("text-primary hover:text-primary", className)}><SparklesIcon /> {label}</Button></PopoverTrigger>
      <PopoverContent align="end" className="w-[26rem] max-w-[calc(100vw-1.5rem)] gap-3 p-3.5">
        {(text || busy) ? <Preview busy={busy}>{text}</Preview> : (
          <Textarea ref={focusFirst} rows={2} value={note} onChange={(e) => setNote(e.target.value)} maxLength={4000} aria-label="What to say" placeholder={hint ?? (kind ? "Anything it should say? You can leave this empty." : "How should it change?")} />
        )}
        {wrong && <ErrorText>{wrong}</ErrorText>}
        {text && !busy ? (
          <div className="flex flex-wrap items-center gap-2">
            {!wrong && <Button type="button" size="sm" onClick={() => { onUse(text.trim()); setOpen(false); clear(); setNote(""); }}>Use it</Button>}
            <Button type="button" size="sm" variant="outline" onClick={clear}><Undo2Icon /> Try again</Button>
            {!wrong && <span className="ml-auto text-xs text-muted-foreground">Read it before you use it.</span>}
          </div>
        ) : busy ? <Button type="button" size="sm" variant="outline" className="justify-self-start self-start" onClick={() => { stop(); clear(); }}>Stop</Button> : (
          <div className="flex flex-wrap gap-1.5">
            {kind && has(part) && <Button type="button" size="sm" onClick={write}>Write it</Button>}
            {change && WAYS.map(([way, name]) => <Button key={way} type="button" size="sm" variant="outline" onClick={() => rewrite(way)}>{name}</Button>)}
            {change && <NativeSelect size="sm" aria-label="Translate" value="" onChange={(e) => rewrite("translate", e.target.value)}><option value="" disabled>Translate</option>{LANGUAGES.map((name) => <option key={name}>{name}</option>)}</NativeSelect>}
            {change && !kind && note.trim() && <Button type="button" size="sm" onClick={() => rewrite("asked")}>Do that</Button>}
          </div>
        )}
      </PopoverContent>
    </Popover>
  );
}

function Preview({ busy, children }: { busy: boolean; children: ReactNode }) {
  return (
    <div aria-live="polite" aria-busy={busy} className="max-h-72 min-h-16 animate-in overflow-y-auto rounded-lg border bg-muted/40 p-3 leading-relaxed whitespace-pre-wrap duration-200 fade-in-0">
      {children}{busy && <span aria-hidden="true" className="ml-0.5 inline-block h-4 w-1.5 animate-pulse rounded-sm bg-primary align-text-bottom" />}
    </div>
  );
}
