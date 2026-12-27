import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BanIcon, CircleCheckIcon, CircleDashedIcon, CircleSlashIcon, CircleXIcon, ClipboardCheckIcon, DownloadIcon, FileUpIcon, PlayIcon, PlusIcon, SparklesIcon, XIcon } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Suspense, lazy, useRef, useState } from "react";
import type { FormEvent } from "react";
import { Link, Outlet, useNavigate, useParams } from "react-router";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import { useAi } from "../../ai/api";
import { useDraft } from "../../ai/Write";
import { api, projectAt, splitPath } from "../../api";
import { refreshLists, useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { ExportButton, TransferMenu, download } from "../../exporting";
import { useDebounced, useTitle } from "../../hooks";
import { ListSkeletons, LoadMore } from "../../loading";
import { MultiSelect } from "../../MultiSelect";
import { changeNow } from "../../pending";
import { SearchSelect } from "../../SearchSelect";
import { TabNav } from "../../TabNav";
import { bugText, tallyOf, testing } from "../../testing";
import type { CaseInput, Outcome, TestCase, TestResult, TestRun, TestRunDetail, TestStep } from "../../testing";
import { ConfirmButton, Empty, ErrorText, Field, Modal, itemName, useCloseModal } from "../../ui";
import { ItemLink } from "../FilterBar";

const CaseImport = lazy(() => import("../../imports").then((all) => ({ default: all.CaseImport })));

const OUTCOMES: { id: Outcome; label: string; icon: LucideIcon; color: string; bar: string }[] = [
  { id: "passed", label: "Passed", icon: CircleCheckIcon, color: "text-emerald-600", bar: "bg-emerald-500" },
  { id: "failed", label: "Failed", icon: CircleXIcon, color: "text-red-600", bar: "bg-red-500" },
  { id: "blocked", label: "Blocked", icon: BanIcon, color: "text-amber-600", bar: "bg-amber-500" },
  { id: "skipped", label: "Skipped", icon: CircleSlashIcon, color: "text-neutral-500", bar: "bg-neutral-400" },
];

const paged = { initialPageParam: null as string | null, getNextPageParam: (last: { next: string | null }) => last.next };

export function TestsShell() {
  const { path } = useProject();
  return (
    <div className="text-sm">
      <div className="mb-4 border-b"><TabNav label="Tests" tabs={[["", "Test cases"], ["runs", "Test runs"]]} base={`/o/${path.replace("/", "/p/")}/tests/`} /></div>
      <Outlet />
    </div>
  );
}

function useAreas() {
  const { path } = useProject();
  return useQuery({ queryKey: ["tests", path, "areas"], queryFn: () => testing.areas(path) }).data ?? [];
}

// ---- Cases ----

export function Cases() {
  const { path, project, canEdit } = useProject();
  const [search, setSearch] = useState("");
  const [area, setArea] = useState("");
  const [editing, setEditing] = useState<TestCase | "new" | null>(null);
  const [importing, setImporting] = useState(false);
  const q = useDebounced(search.trim());
  const areas = useAreas();
  const query = useInfiniteQuery({ queryKey: ["tests", path, "cases", { q, area }], queryFn: ({ pageParam }) => testing.cases(path, { q, area }, pageParam), ...paged });
  useTitle("Test cases", project.name);
  const all = query.data?.pages.flatMap((p) => p.items) ?? [];
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Input type="search" className="sm:max-w-xs" aria-label="Search test cases" placeholder="Search test cases" value={search} onChange={(e) => setSearch(e.target.value)} />
        <SearchSelect label="Area" growing value={area} onChange={setArea} options={[{ value: "", label: "All areas" }, ...areas.map((a) => ({ value: a, label: a }))]} />
        <div className="ml-auto flex gap-2">
          <TransferMenu>
            {canEdit && <DropdownMenuItem onSelect={() => setImporting(true)}><FileUpIcon /> Import from a file</DropdownMenuItem>}
            <DropdownMenuItem onSelect={() => download(`${projectAt(path)}/tests/export`)}><DownloadIcon /> Export as CSV</DropdownMenuItem>
          </TransferMenu>
          {canEdit && <Button onClick={() => setEditing("new")}><PlusIcon /> New test case</Button>}
        </div>
      </div>
      {importing && <Suspense><CaseImport onClose={() => setImporting(false)} /></Suspense>}
      {query.isPending && <ListSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && all.length === 0 && (q || area ? <Empty>No test case matches.</Empty> : (
        <Empty><span className="grid justify-items-center gap-3"><ClipboardCheckIcon className="size-8 text-muted-foreground/60" /> Write down what to check by hand before a release, step by step. A test run then goes through it.</span></Empty>
      ))}
      <ul className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {all.map((c) => (
          <li key={c.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5 transition-colors hover:bg-muted/40">
            <span className="w-12 text-muted-foreground">T-{c.number}</span>
            <button type="button" className="min-w-48 flex-1 text-left font-medium break-words hover:underline" onClick={() => setEditing(c)}>{c.title}</button>
            {c.items.slice(0, 3).map((n) => <ItemLink key={n} number={n} className="text-xs text-muted-foreground hover:underline">{itemName(path, n)}</ItemLink>)}
            {c.area && <Badge variant="secondary">{c.area}</Badge>}
            <span className="w-16 text-right text-xs text-muted-foreground">{c.steps.length} {c.steps.length === 1 ? "step" : "steps"}</span>
          </li>
        ))}
      </ul>
      <LoadMore query={query} skeleton={<ListSkeletons count={2} />} />
      {editing && <Modal title={editing === "new" ? "New test case" : `Test T-${editing.number}`} onClose={() => setEditing(null)}><CaseForm old={editing === "new" ? null : editing} area={area} /></Modal>}
    </div>
  );
}

/** The numbers in "WEB-12, WEB-15". */
const numbersIn = (keys: string) => keys.split(",").map((n) => Number(n.trim().split("-").at(-1))).filter((n) => Number.isInteger(n) && n > 0);

/** Lets the AI suggest steps. They land in the form, for the person to change. */
function SuggestSteps({ about, onSteps }: { about: () => object; onSteps: (steps: TestStep[]) => void }) {
  const { path } = useProject();
  const { org } = splitPath(path);
  const { has } = useAi(org);
  const { busy, wrong, draft } = useDraft(org);
  if (!has("tests")) return null;
  const ask = async () => { const made = await draft<{ steps: TestStep[] }>("steps", about()); if (made?.steps?.length) onSteps(made.steps); };
  return <span className="flex flex-wrap items-center gap-2">{wrong && <ErrorText>{wrong}</ErrorText>}<Button type="button" variant="ghost" size="sm" className="text-primary hover:text-primary" pending={busy} onClick={() => void ask()}><SparklesIcon /> Suggest steps</Button></span>;
}

function CaseForm({ old, area }: { old: TestCase | null; area: string }) {
  const { path, project, canEdit } = useProject();
  const client = useQueryClient();
  const close = useCloseModal();
  const areas = useAreas();
  const form = useRef<HTMLFormElement>(null);
  const [steps, setSteps] = useState<TestStep[]>(old?.steps ?? [{ action: "", expected: "" }]);
  const refresh = () => client.invalidateQueries({ queryKey: ["tests", path] });
  const save = useMutation({
    mutationFn: (body: CaseInput) => (old ? testing.updateCase(path, old.number, { ...body, rev: old.rev }) : testing.createCase(path, body)),
    onSuccess: () => { refresh(); close(); },
  });
  const remove = useMutation({ mutationFn: () => testing.deleteCase(path, old!.number), onSuccess: () => { refresh(); close(); }, onError: (error) => toast.error(error.message) });
  const set = (index: number, change: Partial<TestStep>) => setSteps(steps.map((step, i) => (i === index ? { ...step, ...change } : step)));
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const items = numbersIn(String(form.get("items")));
    save.mutate({ title: String(form.get("title")), area: String(form.get("area")).trim(), items, steps: steps.filter((s) => s.action.trim() || s.expected.trim()) });
  }
  return (
    <form ref={form} className="grid gap-4" onSubmit={onSubmit}>
      <fieldset disabled={!canEdit} className="grid min-w-0 gap-4">
        <Field label="Title"><Input name="title" required maxLength={200} defaultValue={old?.title} placeholder="Reserve a berth for two nights" /></Field>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Area (optional)"><Input name="area" maxLength={80} defaultValue={old?.area ?? area} list="test-areas" placeholder="Booking" autoComplete="off" /></Field>
          <datalist id="test-areas">{areas.map((a) => <option key={a} value={a}>{a}</option>)}</datalist>
          <Field label="Work items it checks (optional)"><Input name="items" defaultValue={old?.items.map((n) => itemName(path, n)).join(", ")} placeholder={`${project.key}-12, ${project.key}-15`} autoComplete="off" /></Field>
        </div>
        <div className="space-y-2">
          <div className="flex min-h-7 flex-wrap items-center justify-between gap-2"><h3 className="font-medium">Steps</h3>{canEdit && <SuggestSteps about={() => { const data = new FormData(form.current!); return { project: project.key, title: String(data.get("title")), area: String(data.get("area")), items: numbersIn(String(data.get("items"))) }; }} onSteps={(more) => setSteps([...steps.filter((s) => s.action.trim() || s.expected.trim()), ...more])} />}</div>
          <ol className="space-y-2">
            {steps.map((step, i) => (
              <li key={i} className="grid animate-in grid-cols-[1.25rem_1fr_1fr_auto] items-start gap-2 duration-150 fade-in-0">
                <span className="pt-2 text-right text-muted-foreground tabular-nums">{i + 1}</span>
                <Textarea rows={2} aria-label={`Step ${i + 1}`} placeholder="Do this" required maxLength={2000} value={step.action} onChange={(e) => set(i, { action: e.target.value })} />
                <Textarea rows={2} aria-label={`Expected result of step ${i + 1}`} placeholder="Then this happens" maxLength={2000} value={step.expected} onChange={(e) => set(i, { expected: e.target.value })} />
                <Button variant="ghost" size="icon-xs" className="mt-1.5" aria-label={`Remove step ${i + 1}`} onClick={() => setSteps(steps.filter((_, n) => n !== i))}><XIcon /></Button>
              </li>
            ))}
          </ol>
          <Button variant="outline" size="sm" disabled={steps.length >= 100} onClick={() => setSteps([...steps, { action: "", expected: "" }])}><PlusIcon /> Add step</Button>
        </div>
      </fieldset>
      {save.isError && <ErrorText>{save.error.message}</ErrorText>}
      {canEdit && (
        <div className="flex items-center justify-between gap-2">
          {old ? <ConfirmButton label="Delete" title={`Delete T-${old.number}?`} action="Delete test case" description="Test runs keep what they noted about it. This can't be undone." onConfirm={() => remove.mutate()} /> : <span />}
          <Button type="submit" pending={save.isPending}>Save test case</Button>
        </div>
      )}
    </form>
  );
}

// ---- Runs ----

function Tally({ tally }: { tally: TestRun["tally"] }) {
  const done = OUTCOMES.reduce((sum, o) => sum + tally[o.id], 0);
  return (
    <div className="grid gap-1">
      <div role="img" aria-label={`${done} of ${tally.total} done: ${OUTCOMES.map((o) => `${tally[o.id]} ${o.label.toLowerCase()}`).join(", ")}`} className="flex h-2 gap-0.5 overflow-hidden rounded-full bg-muted">
        {OUTCOMES.map((o) => tally[o.id] > 0 && <span key={o.id} className={cn("transition-[width] duration-300", o.bar)} style={{ width: `${(tally[o.id] / tally.total) * 100}%` }} />)}
      </div>
      <p className="flex flex-wrap gap-x-3 text-xs text-muted-foreground tabular-nums">
        <span>{done} of {tally.total} done</span>
        {OUTCOMES.map((o) => tally[o.id] > 0 && <span key={o.id} className="flex items-center gap-1"><o.icon className={cn("size-3", o.color)} aria-hidden="true" /> {tally[o.id]} {o.label.toLowerCase()}</span>)}
      </p>
    </div>
  );
}

export function TestRuns() {
  const { path, project, canEdit } = useProject();
  const [creating, setCreating] = useState(false);
  const query = useInfiniteQuery({ queryKey: ["tests", path, "runs"], queryFn: ({ pageParam }) => testing.runs(path, pageParam), ...paged });
  useTitle("Test runs", project.name);
  const all = query.data?.pages.flatMap((p) => p.items) ?? [];
  return (
    <div className="space-y-4">
      <div className="flex items-center gap-2">
        <p className="flex-1 text-muted-foreground">Each run goes through test cases as they are when it starts.</p>
        {canEdit && <Button onClick={() => setCreating(true)}><PlayIcon /> Start test run</Button>}
      </div>
      {query.isPending && <ListSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && all.length === 0 && <Empty>No test runs yet.</Empty>}
      <ul className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {all.map((run) => (
          <li key={run.number} className="grid items-center gap-x-4 gap-y-2 px-3 py-3 transition-colors hover:bg-muted/40 sm:grid-cols-[1fr_20rem]">
            <span className="grid min-w-0">
              <span className="flex items-center gap-2"><Link to={String(run.number)} className="truncate font-medium hover:underline">{run.name}</Link>{!run.open && <Badge variant="secondary">Closed</Badge>}</span>
              <span className="text-xs text-muted-foreground">Started by {run.created_by_name} <time dateTime={run.created_at} title={formatMoment(run.created_at)}>{formatAgo(run.created_at)}</time></span>
            </span>
            <Tally tally={run.tally} />
          </li>
        ))}
      </ul>
      <LoadMore query={query} skeleton={<ListSkeletons count={2} />} />
      {creating && <Modal title="Start a test run" onClose={() => setCreating(false)}><RunForm /></Modal>}
    </div>
  );
}

function RunForm() {
  const { path } = useProject();
  const client = useQueryClient();
  const navigate = useNavigate();
  const close = useCloseModal();
  const [areas, setAreas] = useState<string[]>([]);
  const create = useMutation({
    mutationFn: (name: string) => testing.createRun(path, { name, areas }),
    onSuccess: (run) => {
      client.setQueryData(["tests", path, "run", run.number], run);
      client.invalidateQueries({ queryKey: ["tests", path, "runs"] });
      close();
      navigate(`/o/${path.replace("/", "/p/")}/tests/runs/${run.number}`);
    },
  });
  return (
    <form className="grid gap-4" onSubmit={(e) => { e.preventDefault(); create.mutate(String(new FormData(e.currentTarget).get("name"))); }}>
      <Field label="Name"><Input name="name" required maxLength={120} placeholder="Before release 1.4" autoComplete="off" /></Field>
      <Field label="Areas"><MultiSelect label="Areas" empty="Everything" values={areas} onChange={setAreas} options={useAreas().map((a) => ({ value: a, label: a }))} /></Field>
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={create.isPending}>Start test run</Button>
    </form>
  );
}

export function TestRunPage() {
  const { path, project, canEdit } = useProject();
  const number = Number(useParams().number);
  const client = useQueryClient();
  const navigate = useNavigate();
  const queryKey = ["tests", path, "run", number];
  const query = useQuery({ queryKey, queryFn: () => testing.run(path, number) });
  const [chosen, setChosen] = useState<string | null>(null);
  const [view, setView] = useState<Outcome | "open" | "all">("all");
  const set = useMutation({
    mutationFn: ({ case_id, outcome, note, bug }: TestResult) => testing.setResult(path, number, case_id, { outcome, note, bug }),
    onMutate: (result) => changeNow<TestRunDetail>(client, queryKey, (run) => {
      const results = run.results.map((r) => (r.case_id === result.case_id ? result : r));
      return { ...run, results, tally: tallyOf(results) };
    }),
    onError: (error, _result, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => { if (client.isMutating() === 1) client.invalidateQueries({ queryKey: ["tests", path] }); },
  });
  const setOpen = useMutation({ mutationFn: (open: boolean) => testing.setOpen(path, number, open), onSuccess: (run) => { client.setQueryData(queryKey, run); client.invalidateQueries({ queryKey: ["tests", path, "runs"] }); }, onError: (error) => toast.error(error.message) });
  const remove = useMutation({ mutationFn: () => testing.deleteRun(path, number), onSuccess: () => { client.invalidateQueries({ queryKey: ["tests", path, "runs"] }); navigate("..", { relative: "path" }); }, onError: (error) => toast.error(error.message) });
  const report = useMutation({
    mutationFn: async ({ result, run }: { result: TestResult; run: string }) => {
      const bug = await api.createItem(path, { type: "bug", title: `${result.title} fails`, description: bugText(result, run) });
      await testing.setResult(path, number, result.case_id, { outcome: result.outcome, note: result.note, bug: bug.number });
      return bug;
    },
    onSuccess: (bug) => {
      toast.success(`${itemName(path, bug.number)} created`);
      client.invalidateQueries({ queryKey: ["tests", path] });
      refreshLists(client, path);
    },
    onError: (error) => toast.error(error.message),
  });
  useTitle(query.data?.name ?? "Test run", project.name);
  if (query.isPending) return <ListSkeletons />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  const run = query.data;
  const shown = run.results.filter((r) => view === "all" || (view === "open" ? r.outcome === null : r.outcome === view));
  const at = Math.max(0, shown.findIndex((r) => r.case_id === chosen));
  const result = shown[at];
  const canSet = canEdit && run.open;
  /** Moves on to the next case that nobody has done, which is what one wants nearly always. */
  function decide(current: TestResult, outcome: Outcome) {
    const next = current.outcome === outcome ? null : outcome;
    set.mutate({ ...current, outcome: next, by_name: "You", at: new Date().toISOString() });
    if (next !== "passed" && next !== "skipped") return setChosen(current.case_id);
    const index = run.results.indexOf(current);
    const open = [...run.results.slice(index + 1), ...run.results.slice(0, index)].find((r) => r.outcome === null);
    setChosen((open ?? current).case_id);
  }
  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-center gap-4">
        <h1 className="min-w-48 flex-1 text-xl font-semibold break-words">{run.name} {!run.open && <Badge variant="secondary">Closed</Badge>}</h1>
        <div className="w-80 max-w-full"><Tally tally={run.tally} /></div>
        <ExportButton onExport={() => download(`${projectAt(path)}/test-runs/${number}/export`)} />
        {canEdit && <Button variant="outline" pending={setOpen.isPending} onClick={() => setOpen.mutate(!run.open)}>{run.open ? "Close run" : "Open again"}</Button>}
        {canEdit && <ConfirmButton label="Delete" title={`Delete ${run.name}?`} action="Delete test run" description="All its results are deleted for everyone. This can't be undone." onConfirm={() => remove.mutate()} />}
      </header>
      <div className="grid items-start gap-5 lg:grid-cols-[22rem_minmax(0,1fr)]">
        <div className="space-y-2">
          <SearchSelect label="Show" value={view} onChange={(value) => setView(value as typeof view)} options={[{ value: "all", label: "All tests" }, { value: "open", label: "Not done yet" }, ...OUTCOMES.map((o) => ({ value: o.id, label: o.label, icon: <o.icon className={o.color} /> }))]} />
          <ul className="max-h-[70dvh] divide-y overflow-y-auto rounded-lg border bg-card shadow-xs empty:hidden">
            {shown.map((r) => {
              const look = OUTCOMES.find((o) => o.id === r.outcome);
              const Icon = look?.icon ?? CircleDashedIcon;
              return (
                <li key={r.case_id}>
                  <button type="button" aria-current={r === result} onClick={() => setChosen(r.case_id)} className={cn("flex w-full items-center gap-2.5 px-3 py-2 text-left transition-colors outline-none hover:bg-muted/50 focus-visible:bg-muted", r === result && "bg-primary/10 hover:bg-primary/10")}>
                    <Icon key={r.outcome} role="img" aria-label={look?.label ?? "Not done yet"} className={cn("size-4 shrink-0 animate-in zoom-in-50", look?.color ?? "text-neutral-400")} />
                    <span className="grid min-w-0 flex-1"><span className="truncate">{r.title}</span>{r.area && <span className="truncate text-xs text-muted-foreground">{r.area}</span>}</span>
                    {r.bug && <span className="text-xs text-muted-foreground">{itemName(path, r.bug)}</span>}
                  </button>
                </li>
              );
            })}
          </ul>
          {shown.length === 0 && <Empty>None.</Empty>}
        </div>
        {result && (
          <section key={result.case_id} aria-label={result.title} className="animate-in space-y-4 rounded-lg border bg-card p-4 shadow-xs duration-150 fade-in-0">
            <div><h2 className="text-lg font-medium break-words">{result.title}</h2><p className="text-xs text-muted-foreground">T-{result.number}{result.area && `, ${result.area}`}{result.by_name && result.at && `, ${result.by_name} ${formatAgo(result.at)}`}</p></div>
            {result.steps.length > 0 && (
              <ol className="divide-y rounded-lg border">
                {result.steps.map((step, i) => <li key={i} className="grid gap-x-4 gap-y-1 px-3 py-2.5 sm:grid-cols-[1.25rem_1fr_1fr]"><span className="text-muted-foreground tabular-nums">{i + 1}</span><span className="break-words whitespace-pre-wrap">{step.action}</span><span className="break-words whitespace-pre-wrap text-muted-foreground">{step.expected}</span></li>)}
              </ol>
            )}
            {canSet && (
              <div role="group" aria-label="Result" className="flex flex-wrap gap-2">
                {OUTCOMES.map((o) => <Button key={o.id} variant={result.outcome === o.id ? "secondary" : "outline"} aria-pressed={result.outcome === o.id} onClick={() => decide(result, o.id)}><o.icon className={o.color} /> {o.label}</Button>)}
              </div>
            )}
            <Field label="Note">
              <Textarea
                key={result.note} rows={3} maxLength={5000} readOnly={!canSet} defaultValue={result.note} placeholder={canSet ? "What did you see?" : undefined}
                onBlur={(e) => { if (canSet && e.target.value !== result.note) set.mutate({ ...result, note: e.target.value }); }}
              />
            </Field>
            {result.bug
              ? <p>Reported as <ItemLink number={result.bug} className="font-medium text-primary hover:underline">{itemName(path, result.bug)}</ItemLink></p>
              : canSet && result.outcome === "failed" && <Button variant="outline" pending={report.isPending} onClick={() => report.mutate({ result, run: run.name })}>Create a bug from this</Button>}
          </section>
        )}
      </div>
    </div>
  );
}
