import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDownIcon, ArrowUpIcon, PlusIcon, Trash2Icon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "./api";
import type { Category, Project, StateDef } from "./api";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { NativeSelect } from "./components/ui/native-select";
import { Popover, PopoverContent, PopoverTrigger } from "./components/ui/popover";
import { refreshLists, useProject } from "./data";
import { useGlide } from "./hooks";
import { cn } from "./lib/utils";
import { MultiSelect } from "./MultiSelect";
import { pendingId } from "./pending";
import { SearchSelect } from "./SearchSelect";
import { CATEGORIES, STATE_COLORS, STATE_ICONS, StateIcon } from "./states";
import { ErrorText, Field } from "./ui";

/** Moves one entry of a list up or down. */
export function shifted<T>(list: T[], index: number, by: -1 | 1): T[] {
  const next = [...list];
  const [entry] = next.splice(index, 1);
  next.splice(index + by, 0, entry!);
  return next;
}

export function WorkflowEditor() {
  const { project, path } = useProject();
  const client = useQueryClient();
  const list = useGlide<HTMLOListElement>();
  const [draft, setDraft] = useState<StateDef[] | null>(null);
  /** Where the items of each removed state go. */
  const [moved, setMoved] = useState<Record<string, string>>({});
  const states = draft ?? project.states;
  const removed = project.states.filter((s) => !states.some((o) => o.id === s.id));
  const change = (id: string, fields: Partial<StateDef>) => setDraft(states.map((s) => (s.id === id ? { ...s, ...fields } : s)));

  const save = useMutation({
    mutationFn: () => {
      const targets = Object.fromEntries(removed.map((s) => [s.id, moved[s.id] ?? states[0]!.id]));
      return api.setStates(path, { rev: project.rev, states, moved: targets });
    },
    onSuccess: (saved: Project) => {
      client.setQueryData(["project", path], saved);
      for (const name of ["item", "activity"]) client.invalidateQueries({ queryKey: [name, path] });
      refreshLists(client, path);
      setDraft(null);
      setMoved({});
      toast.success("Workflow saved");
    },
  });

  function remove(id: string) {
    setDraft(states.filter((s) => s.id !== id).map((s) => ({ ...s, next: s.next.filter((n) => n !== id) })));
  }

  return (
    <section className="grid gap-4">
      <div>
        <h2 className="text-base font-medium">Workflow</h2>
        <p className="text-muted-foreground">The columns on the board, from left to right. What counts as finished also decides progress, burndown and velocity.</p>
      </div>
      <ol ref={list} className="grid gap-2">
        {states.map((state, i) => (
          <li key={state.id} className="flex flex-wrap items-end gap-2 rounded-lg border bg-card p-3 shadow-xs">
            <LookPicker state={state} onChange={(look) => change(state.id, look)} />
            <Field label="Name" className="min-w-36 flex-1">
              <Input value={state.name} maxLength={30} required onChange={(e) => change(state.id, { name: e.target.value })} />
            </Field>
            <Field label="Counts as">
              <NativeSelect value={state.category} onChange={(e) => change(state.id, { category: e.target.value as Category })}>
                {CATEGORIES.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
              </NativeSelect>
            </Field>
            <Field label="Limit" className="w-20">
              <Input
                type="number" min={1} max={999} placeholder="None" value={state.limit ?? ""} title="The most items the column should hold. Going over is shown, not blocked."
                onChange={(e) => change(state.id, { limit: e.target.value === "" ? null : e.target.valueAsNumber })}
              />
            </Field>
            <Field label="Can move to" className="min-w-40 flex-1">
              <MultiSelect
                label="Can move to" empty="Anywhere" values={state.next} onChange={(next) => change(state.id, { next })}
                options={states.filter((s) => s.id !== state.id).map((s) => ({ value: s.id, label: s.name || "Unnamed", icon: <StateIcon state={s} /> }))}
              />
            </Field>
            <span className="flex">
              <Button variant="ghost" size="icon" aria-label={`Move ${state.name} left on the board`} disabled={i === 0} onClick={() => setDraft(shifted(states, i, -1))}><ArrowUpIcon /></Button>
              <Button variant="ghost" size="icon" aria-label={`Move ${state.name} right on the board`} disabled={i === states.length - 1} onClick={() => setDraft(shifted(states, i, 1))}><ArrowDownIcon /></Button>
              <Button variant="ghost" size="icon" className="text-destructive hover:text-destructive" aria-label={`Remove ${state.name}`} disabled={states.length <= 2} onClick={() => remove(state.id)}><Trash2Icon /></Button>
            </span>
          </li>
        ))}
      </ol>
      {removed.length > 0 && (
        <ul className="grid gap-2 rounded-lg border border-primary/40 bg-primary/5 p-3">
          {removed.map((s) => (
            <li key={s.id} className="flex flex-wrap items-center gap-2">
              <span>Items in <span className="font-medium">{s.name}</span> go to</span>
              <SearchSelect
                label={`Where items in ${s.name} go`} className="w-44 bg-background" value={moved[s.id] ?? states[0]!.id} onChange={(to) => setMoved({ ...moved, [s.id]: to })}
                options={states.map((o) => ({ value: o.id, label: o.name || "Unnamed", icon: <StateIcon state={o} /> }))}
              />
            </li>
          ))}
        </ul>
      )}
      {save.isError && <ErrorText>{save.error.message}</ErrorText>}
      <div className="flex flex-wrap gap-2">
        <Button
          variant="outline" disabled={states.length >= 12}
          onClick={() => setDraft([...states, { id: pendingId(), name: "", category: "active", icon: "circle-dashed", color: "grey", limit: null, next: [] }])}
        >
          <PlusIcon /> Add state
        </Button>
        {draft && (
          <>
            <Button pending={save.isPending} onClick={() => save.mutate()}>Save workflow</Button>
            <Button variant="ghost" onClick={() => { setDraft(null); setMoved({}); save.reset(); }}>Discard</Button>
          </>
        )}
      </div>
    </section>
  );
}

function LookPicker({ state, onChange }: { state: StateDef; onChange: (look: Partial<StateDef>) => void }) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="outline" size="icon" className="rounded-lg" aria-label={`Icon and colour of ${state.name || "the new state"}`}><StateIcon state={state} /></Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-auto gap-3 p-3">
        <div role="group" aria-label="Icon" className="grid grid-cols-6 gap-1">
          {Object.keys(STATE_ICONS).map((icon) => (
            <Button key={icon} variant="ghost" size="icon" aria-label={icon.replace("-", " ")} aria-pressed={icon === state.icon} className={cn(icon === state.icon && "bg-muted ring-2 ring-primary")} onClick={() => onChange({ icon })}>
              <StateIcon state={{ icon, color: state.color }} />
            </Button>
          ))}
        </div>
        <div role="group" aria-label="Colour" className="flex gap-2">
          {Object.entries(STATE_COLORS).map(([color, { swatch }]) => (
            <button
              key={color} type="button" aria-label={color} aria-pressed={color === state.color} onClick={() => onChange({ color })}
              className={cn("size-6 rounded-full transition duration-150 outline-none hover:scale-110 focus-visible:ring-3 focus-visible:ring-ring/50", swatch, color === state.color && "ring-2 ring-primary ring-offset-2")}
            />
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}
