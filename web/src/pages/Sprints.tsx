import { useMutation, useQueryClient } from "@tanstack/react-query";
import { DownloadIcon, FileUpIcon } from "lucide-react";
import { Suspense, lazy, useState } from "react";
import type { FormEvent } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Progress } from "@/components/ui/progress";
import { Textarea } from "@/components/ui/textarea";
import { cn } from "@/lib/utils";
import { InWords } from "../ai/InWords";
import { api, projectAt, splitPath } from "../api";
import { Burndown } from "../BurndownChart";
import { CapacityTable } from "../CapacityTable";
import { Velocity } from "../VelocityChart";
import type { Sprint } from "../api";
import { refreshLists, useProject, useSprintProgress } from "../data";
import { addDays, formatDay, parseDay, sprintPhase, toDay } from "../dates";
import { TransferMenu, download } from "../exporting";
import { useGlide, useReveal, useTitle, useToday } from "../hooks";
import { LoadMore } from "../loading";
import { changeNow, isPending, pendingId, settle, stableKey } from "../pending";
import { ConfirmButton, Empty, Field, Modal, PageHead, useCloseModal } from "../ui";
import { Skeleton } from "@/components/ui/skeleton";

const SprintImport = lazy(() => import("../imports").then((all) => ({ default: all.SprintImport })));

const LENGTH_DAYS = 14;

/** Starts the day after the last sprint ends, or today when there is none. */
function suggest(sprints: Sprint[]): Omit<Sprint, "id"> {
  const lastEnd = sprints.map((s) => s.end).sort().at(-1);
  const start = lastEnd ? addDays(parseDay(lastEnd), 1) : new Date();
  return { name: `Sprint ${sprints.length + 1}`, goal: "", start: toDay(start), end: toDay(addDays(start, LENGTH_DAYS - 1)) };
}

let forms = 0;

type SprintFields = Omit<Sprint, "id">;

/** A form that is open. `id` is the sprint being edited, or null for a new one. */
interface Editing {
  /** Different each time the form opens, so it starts fresh. */
  form: number;
  id: string | null;
  value: SprintFields;
}

function SprintForm({ editing, onSave }: { editing: Editing; onSave: (editing: Editing) => void }) {
  const close = useCloseModal();
  const [value, setValue] = useState(editing.value);
  const bind = (name: "name" | "goal" | "start" | "end") => ({
    value: value[name],
    onChange: (e: { target: { value: string } }) => setValue({ ...value, [name]: e.target.value }),
  });
  function onSubmit(event: FormEvent) {
    event.preventDefault();
    onSave({ ...editing, value });
    close();
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Name"><Input {...bind("name")} required maxLength={80} /></Field>
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="First day"><Input type="date" {...bind("start")} required /></Field>
        <Field label="Last day"><Input type="date" {...bind("end")} min={value.start} required /></Field>
      </div>
      <Field label="Goal (optional)"><Textarea {...bind("goal")} rows={3} maxLength={500} /></Field>
      <Button type="submit" className="justify-self-end">{editing.id ? "Save sprint" : "Create sprint"}</Button>
    </form>
  );
}

export function Sprints() {
  const { project, path, sprints, canEdit } = useProject();
  const client = useQueryClient();
  const progress = useSprintProgress(path);
  const [search, setSearch] = useState("");
  const text = search.trim().toLowerCase();
  const { shown, query } = useReveal(sprints.filter((s) => `${s.name} ${s.goal}`.toLowerCase().includes(text)));
  useTitle("Sprints", project.name);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [importing, setImporting] = useState(false);
  /** Charts opened or closed by hand. The active sprint's is open to begin with. */
  const [charts, setCharts] = useState<Record<string, boolean>>({});
  const [planning, setPlanning] = useState<Record<string, boolean>>({});
  const list = useGlide<HTMLUListElement>();
  const queryKey = ["sprints", path];
  const save = useMutation({
    mutationFn: ({ id, value }: Editing) => (id ? api.updateSprint(path, { ...value, id }) : api.createSprint(path, value)),
    onMutate: async ({ id, value }) => {
      const temporary = pendingId();
      const undo = await changeNow<Sprint[]>(client, queryKey, (all) =>
        id ? all.map((s) => (s.id === id ? { ...value, id } : s)) : [...all, { ...value, id: temporary }],
      );
      return { undo, temporary };
    },
    onSuccess: (sprint, { id }, { temporary }) => {
      if (id) return;
      settle(sprint.id, temporary);
      client.setQueryData<Sprint[]>(queryKey, (all) => all?.map((s) => (s.id === temporary ? sprint : s)));
    },
    onError: (error, form, context) => {
      toast.error(error.message);
      context?.undo();
      // Brings the form back with what was typed.
      setEditing({ ...form, form: ++forms });
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteSprint(path, id),
    onMutate: (id) => changeNow<Sprint[]>(client, queryKey, (all) => all.filter((s) => s.id !== id)),
    onSettled: () => {
      for (const name of ["sprints", "item"]) client.invalidateQueries({ queryKey: [name, path] });
      refreshLists(client, path);
    },
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  const today = useToday();

  return (
    <div className="w-full">
      <PageHead title="Sprints">
        <div className="flex gap-2">
          <TransferMenu>
            {canEdit && <DropdownMenuItem onSelect={() => setImporting(true)}><FileUpIcon /> Import from a file</DropdownMenuItem>}
            <DropdownMenuItem onSelect={() => download(`${projectAt(path)}/sprints/export`)}><DownloadIcon /> Export as CSV</DropdownMenuItem>
          </TransferMenu>
          {canEdit && <Button onClick={() => setEditing({ form: ++forms, id: null, value: suggest(sprints) })}>New sprint</Button>}
        </div>
      </PageHead>
      {importing && <Suspense><SprintImport onClose={() => setImporting(false)} /></Suspense>}
      {sprints.length > 0 && <Input type="search" className="mb-4 sm:max-w-xs" aria-label="Search sprints" placeholder="Search name or goal" value={search} onChange={(e) => setSearch(e.target.value)} />}
      {sprints.length === 0 ? (
        <Empty>No sprints yet. A sprint is a fixed stretch of time, often two weeks, with a set of items to finish.</Empty>
      ) : shown.length === 0 ? (
        <Empty>No sprints match “{search.trim()}”.</Empty>
      ) : (
        <ul ref={list} className="grid gap-3 text-sm">
          {shown.map((sprint) => {
            const { total, done } = progress.data?.find((p) => p.sprint_id === sprint.id) ?? { total: 0, done: 0 };
            const phase = sprintPhase(sprint, today);
            return (
              <li key={stableKey(sprint.id)} className={cn("grid gap-2.5 rounded-lg border bg-card p-4 shadow-xs transition-[box-shadow,opacity] duration-200 hover:shadow-md", isPending(sprint.id) && "opacity-60")}>
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <h2 className="text-base font-medium">{sprint.name}</h2>
                  <Badge variant={phase === "Active" ? "default" : "secondary"}>{phase}</Badge>
                  <span className="text-muted-foreground">{formatDay(sprint.start)} to {formatDay(sprint.end)}</span>
                </div>
                {sprint.goal && <p className="break-words">{sprint.goal}</p>}
                <div className="flex items-center gap-3 text-muted-foreground">
                  <Progress className="max-w-60" value={total ? (done / total) * 100 : 0} aria-label={`${sprint.name} progress`} />
                  <span className="shrink-0">
                    {progress.isPending ? <Skeleton className="h-3.5 w-28" />
                      : progress.isError ? "Progress didn't load"
                      : total ? `${done} of ${total} ${total === 1 ? "item" : "items"} done` : "No items planned"}
                  </span>
                </div>
                <div className="flex flex-wrap items-center gap-1">
                  {!isPending(sprint.id) && total > 0 && (
                    <Button variant="outline" size="sm" aria-expanded={charts[sprint.id] ?? phase === "Active"} onClick={() => setCharts({ ...charts, [sprint.id]: !(charts[sprint.id] ?? phase === "Active") })}>Burndown</Button>
                  )}
                  {!isPending(sprint.id) && (
                    <Button variant="outline" size="sm" aria-expanded={!!planning[sprint.id]} onClick={() => setPlanning({ ...planning, [sprint.id]: !planning[sprint.id] })}>Capacity</Button>
                  )}
                  <Button asChild variant="outline" size="sm"><Link to={`../board?sprint=${sprint.id}`}>Open board</Link></Button>
                  {canEdit && !isPending(sprint.id) && (
                    <>
                      <Button variant="ghost" size="sm" onClick={() => setEditing({ form: ++forms, id: sprint.id, value: { name: sprint.name, goal: sprint.goal, start: sprint.start, end: sprint.end } })}>Edit</Button>
                      <ConfirmButton
                        label="Delete" title={`Delete ${sprint.name}?`} action="Delete sprint"
                        description="Its items are kept and go back to the backlog."
                        onConfirm={() => remove.mutate(sprint.id)}
                      />
                    </>
                  )}
                </div>
                {total > 0 && (charts[sprint.id] ?? phase === "Active") && <div className="border-t pt-4"><Burndown path={path} sprint={sprint} /></div>}
                {total > 0 && (charts[sprint.id] ?? phase === "Active") && <InWords org={splitPath(path).org} part="sprints" kind="sprint" about={{ project: project.key, sprint: sprint.name }} title={phase === "Ended" ? "How it went" : "How it goes"} hint="What is done, what is at risk, and what to talk about, with the items it rests on." action="Put it in words" />}
                {total > 0 && (charts[sprint.id] ?? phase === "Active") && <InWords org={splitPath(path).org} part="releases" kind="release" about={{ project: project.key, sprint: sprint.name }} title="Release notes" hint="What is new for the people who use it, from the items that are done. You can change it and copy it." action="Write them" ask="For whom? Such as: customers of the shop" />}
                {planning[sprint.id] && <div className="animate-in border-t pt-4 duration-200 fade-in-0 slide-in-from-top-1"><CapacityTable sprint={sprint} /></div>}
              </li>
            );
          })}
        </ul>
      )}
      <LoadMore query={query} skeleton={null} />
      {sprints.some((s) => s.start <= today) && (
        <section aria-label="Velocity" className="mt-3 rounded-lg border bg-card p-4 text-sm shadow-xs"><Velocity path={path} /></section>
      )}
      {editing && (
        <Modal key={editing.form} title={editing.id ? "Edit sprint" : "New sprint"} onClose={() => setEditing((current) => (current === editing ? null : current))}>
          <SprintForm editing={editing} onSave={save.mutate} />
        </Modal>
      )}
    </div>
  );
}
