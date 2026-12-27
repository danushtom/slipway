import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeftIcon, ArrowRightIcon, PencilIcon, PlusIcon, Trash2Icon } from "lucide-react";
import { useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { Link, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Skeleton } from "@/components/ui/skeleton";
import { cn } from "@/lib/utils";
import { api } from "../api";
import type { Dashboard, Definition, ProjectPath, Widget, WidgetKind } from "../api";
import { Burndown } from "../BurndownChart";
import { TEAL, round, timeZone } from "../charts";
import { useProject } from "../data";
import { useGlide, useTitle, useToday } from "../hooks";
import { flatten } from "../lists";
import { LineSkeletons, ProjectSkeleton } from "../loading";
import { changeNow, pendingId } from "../pending";
import { NOT_FINISHED, queryLink, runnable } from "../queries";
import { labelOf, useBreakdown, useSearch } from "../search";
import { SearchSelect } from "../SearchSelect";
import { StateBadge } from "../states";
import { ConfirmButton, Count, Empty, ErrorText, Field, KindIcon, Modal, PageHead, useCloseModal } from "../ui";
import { Velocity } from "../VelocityChart";
import { shifted } from "../WorkflowEditor";
import { ItemLink } from "./FilterBar";
import { Weeks } from "./Overview";

const KINDS: { id: WidgetKind; label: string }[] = [
  { id: "count", label: "Number of items" },
  { id: "breakdown", label: "Bars by a field" },
  { id: "list", label: "List of items" },
  { id: "burndown", label: "Burndown of the current sprint" },
  { id: "velocity", label: "Velocity" },
  { id: "flow", label: "New and finished items by week" },
];
const usesItems = (kind: WidgetKind) => kind === "count" || kind === "breakdown" || kind === "list";
const widget = (kind: WidgetKind, title: string, part: Partial<Widget> = {}): Widget => ({ id: pendingId(), kind, title, wide: false, query_id: null, by: null, measure: "items", ...part });

const starter = (): Widget[] => [
  widget("count", "Open items"),
  widget("breakdown", "Open items by state", { by: "state" }),
  widget("breakdown", "Open items by person", { by: "assignee" }),
  widget("breakdown", "Open items by priority", { by: "priority" }),
  widget("burndown", "Current sprint", { wide: true }),
  widget("flow", "New and finished", { wide: true }),
  widget("velocity", "Velocity", { wide: true }),
];

export function DashboardPage() {
  const { project, path, canEdit } = useProject();
  const client = useQueryClient();
  const [params, setParams] = useSearchParams();
  const [editing, setEditing] = useState(false);
  const [form, setForm] = useState<Widget | null>(null);
  const [naming, setNaming] = useState<"new" | "rename" | null>(null);
  const list = useGlide<HTMLUListElement>();
  const queryKey = ["dashboards", path];
  const dashboards = useQuery({ queryKey, queryFn: () => api.dashboards(path) });
  const current = dashboards.data?.find((d) => d.id === params.get("view")) ?? dashboards.data?.[0];
  useTitle(current?.name ?? "Dashboard", project.name);
  const open = (id: string) => setParams((p) => { p.set("view", id); return p; });

  const create = useMutation({
    mutationFn: (body: { name: string; widgets: Widget[] }) => api.createDashboard(path, body),
    onSuccess: (made) => {
      client.setQueryData<Dashboard[]>(queryKey, (all) => [...(all ?? []), made]);
      open(made.id);
    },
    onError: (error) => toast.error(error.message),
  });
  const save = useMutation({
    scope: { id: `dashboard-${path}` },
    // The revision is read when the change is sent, so two quick ones do not conflict.
    mutationFn: (next: Dashboard) => api.updateDashboard(path, { ...next, rev: client.getQueryData<Dashboard[]>(queryKey)?.find((d) => d.id === next.id)?.rev ?? next.rev }),
    onMutate: (next) => changeNow<Dashboard[]>(client, queryKey, (all) => all.map((d) => (d.id === next.id ? { ...next, rev: d.rev } : d))),
    onSuccess: (saved) => client.setQueryData<Dashboard[]>(queryKey, (all) => all?.map((d) => (d.id === saved.id ? saved : d))),
    onError: (error, _next, undo) => {
      toast.error(error.message);
      undo?.();
      client.invalidateQueries({ queryKey });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteDashboard(path, id),
    onMutate: (id) => changeNow<Dashboard[]>(client, queryKey, (all) => all.filter((d) => d.id !== id)),
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });

  if (dashboards.isPending) return <ProjectSkeleton />;
  if (dashboards.isError && !dashboards.data) return <ErrorText>{dashboards.error.message}</ErrorText>;
  if (!current) {
    return (
      <>
        <PageHead title="Dashboard" />
        <Empty>
          A dashboard shows how the project is doing at a glance.
          {canEdit && <span className="mt-4 block"><Button pending={create.isPending} onClick={() => create.mutate({ name: "Overview", widgets: starter() })}>Create a dashboard</Button></span>}
        </Empty>
      </>
    );
  }
  const setWidgets = (widgets: Widget[]) => save.mutate({ ...current, widgets });

  return (
    <>
      <PageHead title={current.name}>
        <div className="flex flex-wrap items-center gap-2">
          {dashboards.data!.length > 1 && <SearchSelect label="Dashboard" growing className="w-48" value={current.id} onChange={open} options={dashboards.data!.map((d) => ({ value: d.id, label: d.name }))} />}
          {canEdit && editing && (
            <>
              <Button variant="outline" onClick={() => setForm(widget("count", ""))}><PlusIcon /> Add widget</Button>
              <Button variant="ghost" onClick={() => setNaming("rename")}>Rename</Button>
              <Button variant="ghost" onClick={() => setNaming("new")}>New dashboard</Button>
              <ConfirmButton label="Delete" title={`Delete ${current.name}?`} action="Delete dashboard" description="It disappears for everyone. Items and queries are not affected." onConfirm={() => { setEditing(false); remove.mutate(current.id); }} />
            </>
          )}
          {canEdit && <Button variant={editing ? "default" : "outline"} onClick={() => setEditing(!editing)}>{editing ? "Finish editing" : "Edit"}</Button>}
        </div>
      </PageHead>
      {current.widgets.length === 0 && <Empty>This dashboard is empty.{canEdit && " Choose Edit, then Add widget."}</Empty>}
      <ul ref={list} className="grid grid-flow-dense gap-3 text-sm md:grid-cols-2 xl:grid-cols-4">
        {current.widgets.map((w, i) => (
          <li key={w.id} className={cn("flex min-w-0 flex-col gap-3 rounded-xl border bg-card p-4 shadow-xs transition-shadow duration-200 hover:shadow-md", w.wide && "md:col-span-2")}>
            <div className="flex min-h-7 items-center justify-between gap-2">
              <h2 className="font-medium break-words">{w.title}</h2>
              {editing && (
                <span className="flex shrink-0">
                  <Button variant="ghost" size="icon-xs" aria-label={`Move ${w.title} earlier`} disabled={i === 0} onClick={() => setWidgets(shifted(current.widgets, i, -1))}><ArrowLeftIcon /></Button>
                  <Button variant="ghost" size="icon-xs" aria-label={`Move ${w.title} later`} disabled={i === current.widgets.length - 1} onClick={() => setWidgets(shifted(current.widgets, i, 1))}><ArrowRightIcon /></Button>
                  <Button variant="ghost" size="icon-xs" aria-label={`Change ${w.title}`} onClick={() => setForm(w)}><PencilIcon /></Button>
                  <Button variant="ghost" size="icon-xs" className="text-destructive hover:text-destructive" aria-label={`Remove ${w.title}`} onClick={() => setWidgets(current.widgets.filter((o) => o.id !== w.id))}><Trash2Icon /></Button>
                </span>
              )}
            </div>
            <WidgetBody widget={w} />
          </li>
        ))}
      </ul>
      {form && (
        <Modal key={form.id} title={current.widgets.some((w) => w.id === form.id) ? "Change widget" : "Add widget"} onClose={() => setForm(null)}>
          <WidgetForm start={form} onSave={(w) => setWidgets(current.widgets.some((o) => o.id === w.id) ? current.widgets.map((o) => (o.id === w.id ? w : o)) : [...current.widgets, w])} />
        </Modal>
      )}
      {naming && (
        <Modal title={naming === "new" ? "New dashboard" : "Rename dashboard"} onClose={() => setNaming(null)}>
          <NameForm name={naming === "new" ? "" : current.name} onSave={(name) => (naming === "new" ? create.mutate({ name, widgets: starter() }) : save.mutate({ ...current, name }))} />
        </Modal>
      )}
    </>
  );
}

function NameForm({ name, onSave }: { name: string; onSave: (name: string) => void }) {
  const close = useCloseModal();
  return (
    <form className="grid gap-4" onSubmit={(e: FormEvent<HTMLFormElement>) => { e.preventDefault(); onSave(String(new FormData(e.currentTarget).get("name"))); close(); }}>
      <Field label="Name"><Input name="name" defaultValue={name} required maxLength={80} /></Field>
      <Button type="submit" className="justify-self-end">Save</Button>
    </form>
  );
}

function WidgetForm({ start, onSave }: { start: Widget; onSave: (widget: Widget) => void }) {
  const { project, path } = useProject();
  const close = useCloseModal();
  const [value, setValue] = useState(start);
  const queries = useQuery({ queryKey: ["queries", path], queryFn: () => api.queries(path) });
  const set = (part: Partial<Widget>) => setValue({ ...value, ...part });
  const fields = [
    { value: "state", label: "State" }, { value: "assignee", label: "Assignee" }, { value: "type", label: "Type" }, { value: "priority", label: "Priority" },
    { value: "sprint", label: "Sprint" }, { value: "tags", label: "Tags" }, ...project.fields.filter((f) => f.kind === "choice").map((f) => ({ value: `field:${f.id}`, label: f.name })),
  ];
  function onSubmit(event: FormEvent) {
    event.preventDefault();
    onSave({ ...value, by: value.kind === "breakdown" ? (value.by ?? "state") : null, query_id: usesItems(value.kind) ? value.query_id : null });
    close();
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Shows">
        <NativeSelect className="w-full" value={value.kind} onChange={(e) => set({ kind: e.target.value as WidgetKind })}>{KINDS.map((k) => <option key={k.id} value={k.id}>{k.label}</option>)}</NativeSelect>
      </Field>
      <Field label="Title"><Input value={value.title} onChange={(e) => set({ title: e.target.value })} required maxLength={80} /></Field>
      {usesItems(value.kind) && (
        <Field label="Items">
          <SearchSelect
            label="Items" growing value={value.query_id ?? ""} onChange={(id) => set({ query_id: id || null })} selected={{ value: value.query_id ?? "", label: "Deleted query" }}
            options={[{ value: "", label: "Everything not finished" }, ...(queries.data ?? []).filter((q) => q.shared).map((q) => ({ value: q.id, label: q.name }))]}
          />
          <span className="text-muted-foreground">Any query shared with the project can be used. <Link to="../queries" className="text-primary underline">Make one</Link></span>
        </Field>
      )}
      {value.kind === "breakdown" && <Field label="A bar for each"><SearchSelect label="A bar for each" growing value={value.by ?? "state"} onChange={(by) => set({ by })} options={fields} /></Field>}
      {(value.kind === "breakdown" || value.kind === "count") && (
        <Field label="Count">
          <NativeSelect className="w-full" value={value.measure} onChange={(e) => set({ measure: e.target.value as Widget["measure"] })}><option value="items">Items</option><option value="points">Points</option></NativeSelect>
        </Field>
      )}
      <label className="flex items-center gap-2 text-sm"><input type="checkbox" className="size-4 accent-primary" checked={value.wide} onChange={(e) => set({ wide: e.target.checked })} /> Twice as wide</label>
      <Button type="submit" className="justify-self-end">Save widget</Button>
    </form>
  );
}

function WidgetBody({ widget: w }: { widget: Widget }) {
  const { project, path, sprints } = useProject();
  const today = useToday();
  const queries = useQuery({ queryKey: ["queries", path], queryFn: () => api.queries(path), enabled: !!w.query_id });
  if (w.kind === "velocity") return <Velocity path={path} />;
  if (w.kind === "flow") return <Flow path={path} />;
  if (w.kind === "burndown") {
    const active = sprints.find((s) => s.start <= today && s.end >= today);
    return active ? <Burndown path={path} sprint={active} /> : <p className="text-muted-foreground">No sprint is running right now.</p>;
  }
  if (w.query_id && queries.isPending) return <LineSkeletons />;
  const query = queries.data?.find((q) => q.id === w.query_id);
  if (w.query_id && !query) return <p className="text-muted-foreground">Its query was deleted or is no longer shared.</p>;
  const definition = runnable(query?.definition ?? NOT_FINISHED, project);
  if (w.kind === "breakdown") return <Bars definition={definition} by={w.by ?? "state"} measure={w.measure} />;
  return w.kind === "count" ? <Total definition={definition} measure={w.measure} queryId={w.query_id} /> : <ItemList definition={definition} queryId={w.query_id} />;
}

function Flow({ path }: { path: ProjectPath }) {
  const today = useToday();
  const zone = timeZone();
  const weeks = useQuery({ queryKey: ["flow", path, today, zone], queryFn: () => api.flow(path, today, zone) });
  if (weeks.isError && !weeks.data) return <ErrorText>{weeks.error.message}</ErrorText>;
  return weeks.data ? <Weeks weeks={weeks.data} plain /> : <LineSkeletons />;
}

function Total({ definition, measure, queryId }: { definition: Definition; measure: Widget["measure"]; queryId: string | null }) {
  const { path } = useProject();
  const query = useSearch(path, definition, 1);
  const first = query.data?.pages[0];
  if (query.isError && !first) return <ErrorText>{query.error.message}</ErrorText>;
  if (!first) return <Skeleton className="h-12 w-24" />;
  return (
    <Link to={`../queries${queryId ? `?saved=${queryId}` : ""}`} className="grid gap-1 rounded-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50">
      <Count value={round((measure === "points" ? first.points : first.total) ?? 0)} className="text-5xl leading-none font-semibold" />
      <span className="text-muted-foreground">{measure}</span>
    </Link>
  );
}

function Bars({ definition, by, measure }: { definition: Definition; by: string; measure: Widget["measure"] }) {
  const { project, path, sprints } = useProject();
  const groups = useBreakdown(path, definition, by);
  if (groups.isError && !groups.data) return <ErrorText>{groups.error.message}</ErrorText>;
  if (!groups.data) return <LineSkeletons />;
  if (groups.data.length === 0) return <p className="text-muted-foreground">Nothing to count.</p>;
  // States and priorities have an order of their own; everything else goes from most to least.
  const place = (value: unknown) => (by === "priority" ? Number(value) : project.states.findIndex((s) => s.id === value));
  const sorted = by === "state" || by === "priority" ? groups.data.toSorted((a, b) => place(a.value) - place(b.value)) : groups.data.toSorted((a, b) => b[measure] - a[measure]);
  const shown = sorted.length > 8 ? sorted.slice(0, 7) : sorted;
  // Each bar opens the items that it stands for. "Any of these" can't be narrowed by one more.
  const link = (value: unknown) => (definition.match === "all" && definition.conditions.length < 20 ? `../${queryLink({ ...definition, conditions: [...definition.conditions, value === null && by === "tags" ? { field: by, test: "empty", values: [] } : { field: by, test: "is", values: [value as string | null] }] })}` : undefined);
  const rest = sorted.slice(shown.length).reduce((sum, g) => ({ items: sum.items + g.items, points: sum.points + g.points }), { items: 0, points: 0 });
  const rows = [...shown.map((g) => ({ ...labelOf(by, g.value, project, sprints), to: link(g.value), items: g.items, points: g.points })), ...(sorted.length > shown.length ? [{ label: "Everything else", icon: undefined, to: undefined, ...rest }] : [])];
  const top = Math.max(...rows.map((r) => r[measure]), 1);
  return (
    <ul className="grid gap-1">
      {rows.map((r) => (
        <li key={r.label} title={`${r.label}: ${r.items} items, ${round(r.points)} points`}>
          <BarLink to={r.to}>
            <span className="flex items-center gap-1.5"><span className="flex min-w-0 items-center gap-1.5 group-hover/bar:text-primary [&_svg]:shrink-0">{r.icon}<span className="truncate">{r.label}</span></span></span>
            <span className="flex items-center gap-2">
              <span aria-hidden="true" className="h-3 rounded-r-[4px] transition-[width,filter] duration-300 group-hover/bar:brightness-110" style={{ width: `${(r[measure] / top) * 82}%`, minWidth: r[measure] ? 3 : 0, background: TEAL }} />
              <span className="font-medium tabular-nums">{round(r[measure])}</span>
            </span>
          </BarLink>
        </li>
      ))}
    </ul>
  );
}

function BarLink({ to, children }: { to: string | undefined; children: ReactNode }) {
  const look = "group/bar -mx-1.5 grid gap-1 rounded-lg px-1.5 py-0.5";
  return to ? <Link to={to} className={cn(look, "transition-colors outline-none hover:bg-muted/60 focus-visible:ring-3 focus-visible:ring-ring/50")}>{children}</Link> : <span className={look}>{children}</span>;
}

function ItemList({ definition, queryId }: { definition: Definition; queryId: string | null }) {
  const { path } = useProject();
  const query = useSearch(path, definition, 8);
  const items = flatten(query.data).slice(0, 8);
  const total = query.data?.pages[0]?.total ?? 0;
  if (query.isError && !query.data) return <ErrorText>{query.error.message}</ErrorText>;
  if (!query.data) return <LineSkeletons />;
  if (items.length === 0) return <p className="text-muted-foreground">Nothing here.</p>;
  return (
    <>
      <ul className="divide-y">
        {items.map((item) => (
          <li key={item.number} className="flex items-center gap-2 py-2 first:pt-0">
            <KindIcon kind={item.type} /><ItemLink number={item.number} className="min-w-0 flex-1 truncate hover:underline">{item.title}</ItemLink><StateBadge id={item.state} />
          </li>
        ))}
      </ul>
      {total > items.length && <Link to={`../queries${queryId ? `?saved=${queryId}` : ""}`} className="text-primary underline">See all {total}</Link>}
    </>
  );
}
