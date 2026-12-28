import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDownIcon, ArrowUpIcon, CheckIcon, CircleAlertIcon, HistoryIcon, SearchIcon, SparklesIcon, SquareIcon, SquarePenIcon, Trash2Icon, TriangleAlertIcon, XIcon } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { useLocation } from "react-router";
import { toast } from "sonner";
import { Button } from "../components/ui/button";
import { formatAgo } from "../dates";
import { cn } from "../lib/utils";
import { LineSkeletons } from "../loading";
import { NAME } from "./about";
import { Answer } from "./Answer";
import { aiApi, listen, useAi } from "./api";
import type { News, Shown, Want } from "./api";
import { closeAssistant, usePanel } from "./store";
import { readable } from "./words";

/** What is inside the panel. It is fetched when someone first opens it. */
export function Talk({ org }: { org: string }) {
  const client = useQueryClient();
  const { pathname } = useLocation();
  const { state } = useAi(org);
  const { ask: wanted } = usePanel();
  const [chat, setChat] = useState<string | null>(null);
  const [title, setTitle] = useState("");
  const [shown, setShown] = useState<Shown[]>([]);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState<string | null>(null);
  const [past, setPast] = useState(false);
  const [draft, setDraft] = useState("");
  const [choices, setChoices] = useState<Record<string, boolean>>({});
  const stop = useRef<AbortController | null>(null);
  const field = useRef<HTMLTextAreaElement>(null);

  // Leaving the panel stops the answer, and what was read of it stays in the conversation.
  useEffect(() => { field.current?.focus(); return () => stop.current?.abort(); }, []);

  /** Says whether the conversation is still the open one when it is done. */
  const run = useCallback(async (path: string, body: unknown, takeBack?: () => void): Promise<boolean> => {
    const control = new AbortController();
    stop.current = control;
    setBusy(true);
    setWrong(null);
    let words = "";
    /** Puts down what was said so far, before something else comes. */
    const settle = (next?: Shown) => {
      const said = words;
      words = "";
      setText("");
      setShown((all) => [...all, ...(said.trim() ? [{ kind: "said" as const, text: said }] : []), ...(next ? [next] : [])]);
    };
    const heard = (news: News) => {
      if (news.type === "chat") { setChat(news.id); setTitle(news.title); }
      else if (news.type === "text") { words += news.text; setText(words); }
      else if (news.type === "using") settle({ kind: "used", title: news.title, failed: false });
      else if (news.type === "wants") settle({ kind: "wants", ...news.want });
      else if (news.type === "wrong") { setWrong(news.error); takeBack?.(); }
      else if (news.type === "done") { settle(); if (news.kept === false) setChat(null); }
    };
    try {
      await listen(path, body, control.signal, heard);
      // Another conversation may be open by now, which this has nothing to do with.
      if (stop.current !== control) return false;
      if (control.signal.aborted) settle();
    } catch (error) {
      if (stop.current !== control) return false;
      settle();
      setWrong(error instanceof Error ? error.message : "That did not work.");
      takeBack?.();
    } finally {
      void client.invalidateQueries({ queryKey: ["ai", org] });
      void client.invalidateQueries({ queryKey: ["ai-chats", org] });
    }
    setBusy(false);
    stop.current = null;
    return true;
  }, [client, org]);

  const send = useCallback((question: string) => {
    const asked = question.trim();
    if (!asked) return;
    setPast(false);
    setDraft("");
    // Whoever goes on asking has said no to what still waits.
    setShown((all) => [...all.map((one) => (one.kind === "wants" && one.state === "waiting" ? { ...one, state: "refused" as const } : one)), { kind: "asked", text: asked }]);
    void run(`/orgs/${org}/ai/ask`, { chat, text: asked, page: pathname }, () => {
      // The server forgets it too, with everything it looked up for it.
      setShown((all) => all.slice(0, all.findLastIndex((one) => one.kind === "asked")));
      setDraft((now) => now || asked);
    });
  }, [chat, org, pathname, run]);

  // Something on a page opened the panel with a question.
  const last = useRef(0);
  useEffect(() => {
    if (!wanted || wanted.n === last.current || busy) return;
    last.current = wanted.n;
    send(wanted.text);
  }, [wanted, busy, send]);

  /** Puts another conversation into the panel, or none. */
  function turnTo(found: { id: string; title: string; shown: Shown[] } | null) {
    stop.current?.abort();
    stop.current = null;
    setChat(found?.id ?? null); setTitle(found?.title ?? ""); setShown(found?.shown ?? []);
    setText(""); setWrong(null); setPast(false); setBusy(false); setChoices({});
  }

  function begin() {
    turnTo(null);
    field.current?.focus();
  }

  async function open(id: string) {
    try {
      turnTo(await aiApi.chat(org, id));
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "That did not work.");
    }
  }

  const waiting = shown.filter((one): one is Shown & { kind: "wants" } => one.kind === "wants" && one.state === "waiting");
  function decide(id: string, yes: boolean) {
    const all = { ...choices, [id]: yes };
    setChoices(all);
    if (waiting.some((one) => !(one.id in all))) return;
    const said = waiting.filter((one) => all[one.id]).map((one) => one.id);
    setShown((list) => list.map((one) => (one.kind === "wants" && one.state === "waiting" ? { ...one, state: all[one.id] ? "done" : "refused" } : one)));
    setChoices({});
    void run(`/orgs/${org}/ai/chats/${chat}/decide`, { yes: said }).then(async (open) => {
      // What came of it is on the server.
      const found = open && chat && (await aiApi.chat(org, chat).catch(() => null));
      if (found && !found.busy && !stop.current) setShown(found.shown);
    });
  }

  function press(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (!busy) send(draft);
    }
  }

  const left = state ? state.most - state.used : 1;
  return (
    <>
      <header className="flex h-12 shrink-0 items-center gap-1 border-b pr-2 pl-4">
        <SparklesIcon className="size-4 shrink-0 text-primary" aria-hidden="true" />
        <h2 className="ml-1 min-w-0 flex-1 truncate font-medium">{past ? "Earlier conversations" : title || "Assistant"}</h2>
        <Button variant="ghost" size="icon-sm" aria-label="Earlier conversations" title="Earlier conversations" aria-pressed={past} onClick={() => setPast(!past)} className={cn(past && "bg-muted")}><HistoryIcon /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="New conversation" title="New conversation" onClick={begin}><SquarePenIcon /></Button>
        <Button variant="ghost" size="icon-sm" aria-label="Close the assistant" title="Close (Ctrl+J)" onClick={closeAssistant}><XIcon /></Button>
      </header>
      {past ? <Past org={org} current={chat} onOpen={open} onGone={begin} /> : (
        <Scroll watch={[shown.length, text]}>
          {shown.length === 0 && !busy && <Start examples={state?.examples ?? []} onAsk={send} />}
          {shown.map((one, i) => <Entry key={i} one={one} choice={one.kind === "wants" ? choices[one.id] : undefined} onDecide={busy ? undefined : decide} />)}
          {text && <Answer>{text}</Answer>}
          {busy && !text && <Thinking />}
          {wrong && <p role="alert" className="flex animate-in gap-2 rounded-lg border border-red-200 bg-red-50 p-3 text-red-900 duration-200 fade-in-0"><CircleAlertIcon className="mt-0.5 size-4 shrink-0" aria-hidden="true" /> {wrong}</p>}
        </Scroll>
      )}
      {!past && (
        <form className="shrink-0 p-3 pt-1" onSubmit={(e) => { e.preventDefault(); send(draft); }}>
          <div className="flex items-end gap-1 rounded-2xl border bg-card p-1.5 shadow-xs transition-shadow focus-within:border-primary/50 focus-within:ring-3 focus-within:ring-primary/15">
            <textarea
              ref={field} value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={press} rows={1} maxLength={8000} aria-label="Your question"
              placeholder={left <= 0 ? "No answers left this month" : shown.length ? "Go on asking" : `Ask about anything in ${NAME}`} disabled={left <= 0}
              className="max-h-40 min-h-8 flex-1 resize-none bg-transparent px-2.5 py-1.5 field-sizing-content outline-none placeholder:text-muted-foreground"
            />
            {busy
              ? <Button type="button" size="icon-sm" variant="outline" className="rounded-full" aria-label="Stop" title="Stop" onClick={() => stop.current?.abort()}><SquareIcon className="fill-current" /></Button>
              : <Button type="submit" size="icon-sm" className="rounded-full" aria-label="Send" disabled={!draft.trim() || left <= 0}><ArrowUpIcon /></Button>}
          </div>
          <p className="mt-1.5 text-center text-xs text-muted-foreground">{state && left <= Math.max(5, state.most * 0.1) ? `${Math.max(0, left)} of ${state.most} answers are left this month.` : "It can be wrong. Open what it links to, to check."}</p>
        </form>
      )}
    </>
  );
}

/** Stays at the end while something is being written, unless the person has scrolled up to read. */
function Scroll({ watch, children }: { watch: unknown[]; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const [away, setAway] = useState(false);
  const end = (behavior: ScrollBehavior) => box.current?.scrollTo({ top: box.current.scrollHeight, behavior });
  // oxlint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { if (!away) end("auto"); }, [...watch]);
  return (
    <div className="relative min-h-0 flex-1">
      <div ref={box} aria-live="polite" onScroll={(e) => { const { scrollTop, scrollHeight, clientHeight } = e.currentTarget; setAway(scrollHeight - scrollTop - clientHeight > 80); }} className="flex h-full flex-col gap-3 overflow-y-auto p-4">{children}</div>
      {away && <Button size="icon-sm" variant="outline" aria-label="To the end" onClick={() => end("smooth")} className="absolute bottom-3 left-1/2 -translate-x-1/2 animate-in rounded-full bg-background shadow-md fade-in-0 zoom-in-90"><ArrowDownIcon /></Button>}
    </div>
  );
}

function Start({ examples, onAsk }: { examples: string[]; onAsk: (question: string) => void }) {
  return (
    <div className="my-auto grid gap-4 py-6">
      <div className="grid justify-items-center gap-2 text-center">
        <span className="grid size-11 animate-in place-items-center rounded-full bg-primary/10 text-primary duration-300 zoom-in-75"><SparklesIcon className="size-5" aria-hidden="true" /></span>
        <h3 className="text-base font-semibold">What do you want to know?</h3>
        <p className="max-w-xs text-muted-foreground">It looks up what you can see here, and asks you before it changes anything.</p>
      </div>
      <ul className="grid gap-2">
        {examples.map((example, i) => (
          <li key={example} className="animate-in fill-mode-backwards duration-300 fade-in-0 slide-in-from-bottom-2" style={{ animationDelay: `${i * 50}ms` }}>
            <button type="button" onClick={() => onAsk(example)} className="w-full rounded-xl border bg-card px-3.5 py-2.5 text-left shadow-xs transition duration-150 outline-none hover:-translate-y-px hover:border-primary/40 hover:shadow-md focus-visible:ring-3 focus-visible:ring-ring/50 active:scale-[0.99]">{example}</button>
          </li>
        ))}
      </ul>
    </div>
  );
}

const Thinking = () => (
  <p role="status" className="flex animate-in items-center gap-2 text-muted-foreground duration-300 fade-in-0">
    <span className="flex gap-1" aria-hidden="true">{[0, 150, 300].map((delay) => <span key={delay} className="size-1.5 animate-bounce rounded-full bg-primary/60 motion-reduce:animate-none" style={{ animationDelay: `${delay}ms` }} />)}</span>
    <span className="sr-only">Working on it</span>
  </p>
);

function Entry({ one, choice, onDecide }: { one: Shown; choice?: boolean; onDecide?: (id: string, yes: boolean) => void }) {
  if (one.kind === "asked") return <p className="ml-auto max-w-[85%] animate-in rounded-2xl rounded-br-md bg-primary/10 px-3.5 py-2 break-words whitespace-pre-wrap duration-200 fade-in-0 slide-in-from-bottom-2">{one.text}</p>;
  if (one.kind === "said") return <Answer>{one.text}</Answer>;
  if (one.kind === "used") return <p className={cn("-my-1 flex animate-in items-center gap-2 text-xs text-muted-foreground duration-200 fade-in-0", one.failed && "text-amber-800")}>{one.failed ? <TriangleAlertIcon className="size-3.5" aria-hidden="true" /> : <SearchIcon className="size-3.5" aria-hidden="true" />} {one.title}{one.failed && ", which did not work"}</p>;
  return <WantCard want={one} choice={choice} onDecide={onDecide} />;
}

const ENDED: Record<Want["state"], string> = { waiting: "", done: "Done", refused: "Not done", failed: "That did not work" };

/** Something it wants to do. It says what in its own words, and below stands what is really sent. */
function WantCard({ want, choice, onDecide }: { want: Want; choice?: boolean; onDecide?: (id: string, yes: boolean) => void }) {
  const [all, setAll] = useState(false);
  const lines = all ? want.lines : want.lines.slice(0, 5);
  const open = want.state === "waiting";
  return (
    <section aria-label={want.title} className={cn("animate-in rounded-xl border bg-card p-3.5 shadow-xs duration-300 fade-in-0 slide-in-from-bottom-2", open && (want.destroys ? "border-red-300" : "border-primary/40"))}>
      <h4 className="font-medium">{want.title}</h4>
      {want.says && <p className="mt-0.5">{want.says}</p>}
      {want.lines.length > 0 && (
        <dl className="mt-2.5 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 rounded-lg bg-muted/60 p-2.5 text-xs">
          {lines.map(([name, value]) => [<dt key={name} className="text-muted-foreground first-letter:uppercase">{name}</dt>, <dd key={`${name}=`} className="max-h-28 overflow-y-auto break-words whitespace-pre-wrap">{readable(value)}</dd>])}
        </dl>
      )}
      {want.lines.length > 5 && <Button variant="link" size="sm" className="h-auto p-0 pt-1.5" onClick={() => setAll(!all)}>{all ? "Less" : `All ${want.lines.length} fields`}</Button>}
      {!open ? (
        <p className={cn("mt-2.5 flex items-center gap-1.5 text-xs font-medium", want.state === "done" ? "text-emerald-700" : want.state === "failed" ? "text-red-700" : "text-muted-foreground")}>
          {want.state === "done" ? <CheckIcon className="size-3.5 animate-in zoom-in-50" aria-hidden="true" /> : <XIcon className="size-3.5" aria-hidden="true" />} {ENDED[want.state]}{want.note && `: ${want.note}`}
        </p>
      ) : (
        <div className="mt-3 flex items-center gap-2">
          <Button size="sm" variant={want.destroys ? "destructive" : "default"} disabled={!onDecide || choice !== undefined} onClick={() => onDecide?.(want.id, true)}>Yes, do it</Button>
          <Button size="sm" variant="outline" disabled={!onDecide || choice !== undefined} onClick={() => onDecide?.(want.id, false)}>No</Button>
          {choice !== undefined && <span className="text-xs text-muted-foreground">{choice ? "Yes" : "No"}. Decide on the others too.</span>}
        </div>
      )}
    </section>
  );
}

function Past({ org, current, onOpen, onGone }: { org: string; current: string | null; onOpen: (id: string) => void; onGone: () => void }) {
  const client = useQueryClient();
  const chats = useQuery({ queryKey: ["ai-chats", org], queryFn: () => aiApi.chats(org) });
  async function forget(id: string) {
    client.setQueryData(["ai-chats", org], chats.data?.filter((one) => one.id !== id));
    if (id === current) onGone();
    await aiApi.forget(org, id).catch((error: Error) => toast.error(error.message));
    void client.invalidateQueries({ queryKey: ["ai-chats", org] });
  }
  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-2">
      {chats.isPending && <div className="p-2"><LineSkeletons count={4} /></div>}
      {chats.isError && <p className="p-3 text-muted-foreground">{chats.error.message}</p>}
      {chats.data?.length === 0 && <p className="p-6 text-center text-muted-foreground">There are none yet.</p>}
      <ul className="grid gap-0.5">
        {chats.data?.map((one) => (
          <li key={one.id} className={cn("group flex items-center rounded-lg transition-colors hover:bg-muted/70", one.id === current && "bg-primary/5")}>
            <button type="button" onClick={() => onOpen(one.id)} className="min-w-0 flex-1 rounded-lg px-3 py-2 text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"><span className="block truncate">{one.title}</span><span className="text-xs text-muted-foreground">{formatAgo(one.at)}</span></button>
            <Button variant="ghost" size="icon-sm" aria-label={`Delete ${one.title}`} className="mr-1 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100 max-sm:opacity-100" onClick={() => void forget(one.id)}><Trash2Icon /></Button>
          </li>
        ))}
      </ul>
      {!!chats.data?.length && <p className="p-3 text-xs text-muted-foreground">Only you can see these. Each is deleted 30 days after you last used it.</p>}
    </div>
  );
}

