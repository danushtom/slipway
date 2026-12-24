import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDownIcon, ArrowUpIcon, PlusIcon, Trash2Icon, XIcon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { api } from "./api";
import type { FieldDef, FieldKind, Kind, Project } from "./api";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { NativeSelect } from "./components/ui/native-select";
import { refreshLists, useProject } from "./data";
import { useGlide } from "./hooks";
import { MultiSelect } from "./MultiSelect";
import { isPending, pendingId } from "./pending";
import { kindOptions } from "./SearchSelect";
import { ErrorText, Field } from "./ui";
import { shifted } from "./WorkflowEditor";

const KINDS: { id: FieldKind; label: string }[] = [
  { id: "text", label: "Text" },
  { id: "number", label: "Number" },
  { id: "date", label: "Date" },
  { id: "choice", label: "Choice" },
];

export function FieldsEditor() {
  const { project, path } = useProject();
  const client = useQueryClient();
  const list = useGlide<HTMLOListElement>();
  const [draft, setDraft] = useState<FieldDef[] | null>(null);
  const fields = draft ?? project.fields;
  const lost = project.fields.filter((f) => !fields.some((o) => o.id === f.id));
  const change = (id: string, part: Partial<FieldDef>) => setDraft(fields.map((f) => (f.id === id ? { ...f, ...part } : f)));
  const save = useMutation({
    mutationFn: () => api.setFields(path, { rev: project.rev, fields }),
    onSuccess: (saved: Project) => {
      client.setQueryData(["project", path], saved);
      client.invalidateQueries({ queryKey: ["item", path] });
      refreshLists(client, path);
      setDraft(null);
      toast.success("Fields saved");
    },
  });

  return (
    <section className="grid gap-4">
      <div>
        <h2 className="text-base font-medium">Fields</h2>
        <p className="text-muted-foreground">Extra details to keep on this project's items, such as a severity or a due date. Queries and dashboards can use them too.</p>
      </div>
      <ol ref={list} className="grid gap-2 empty:hidden">
        {fields.map((field, i) => (
          <li key={field.id} className="grid gap-3 rounded-lg border bg-card p-3 shadow-xs">
            <div className="flex flex-wrap items-end gap-2">
              <Field label="Name" className="min-w-40 flex-1"><Input value={field.name} maxLength={40} required onChange={(e) => change(field.id, { name: e.target.value })} /></Field>
              <Field label="Kind">
                <NativeSelect value={field.kind} disabled={!isPending(field.id)} title={isPending(field.id) ? undefined : "The kind can't change once the field is saved"} onChange={(e) => change(field.id, { kind: e.target.value as FieldKind })}>
                  {KINDS.map((k) => <option key={k.id} value={k.id}>{k.label}</option>)}
                </NativeSelect>
              </Field>
              <Field label="Used for" className="min-w-40 flex-1">
                <MultiSelect label="Used for" empty="All types" values={field.types} options={kindOptions()} onChange={(types) => change(field.id, { types: types as Kind[] })} />
              </Field>
              <label className="flex h-8 items-center gap-2"><input type="checkbox" className="size-4 accent-primary" checked={field.on_card} onChange={(e) => change(field.id, { on_card: e.target.checked })} /> Show on cards</label>
              <span className="flex">
                <Button variant="ghost" size="icon" aria-label={`Move ${field.name} up`} disabled={i === 0} onClick={() => setDraft(shifted(fields, i, -1))}><ArrowUpIcon /></Button>
                <Button variant="ghost" size="icon" aria-label={`Move ${field.name} down`} disabled={i === fields.length - 1} onClick={() => setDraft(shifted(fields, i, 1))}><ArrowDownIcon /></Button>
                <Button variant="ghost" size="icon" className="text-destructive hover:text-destructive" aria-label={`Remove ${field.name}`} onClick={() => setDraft(fields.filter((f) => f.id !== field.id))}><Trash2Icon /></Button>
              </span>
            </div>
            {field.kind === "choice" && <Options field={field} onChange={(options) => change(field.id, { options })} />}
          </li>
        ))}
      </ol>
      {lost.length > 0 && <p className="rounded-lg border border-destructive/40 bg-destructive/5 p-3">Saving deletes {lost.map((f) => f.name).join(", ")} and what items hold in {lost.length === 1 ? "it" : "them"}. This can't be undone.</p>}
      {save.isError && <ErrorText>{save.error.message}</ErrorText>}
      <div className="flex flex-wrap gap-2">
        <Button variant="outline" disabled={fields.length >= 30} onClick={() => setDraft([...fields, { id: pendingId(), name: "", kind: "text", options: [], types: [], on_card: false }])}><PlusIcon /> Add field</Button>
        {draft && (
          <>
            <Button pending={save.isPending} onClick={() => save.mutate()}>Save fields</Button>
            <Button variant="ghost" onClick={() => { setDraft(null); save.reset(); }}>Discard</Button>
          </>
        )}
      </div>
    </section>
  );
}

function Options({ field, onChange }: { field: FieldDef; onChange: (options: FieldDef["options"]) => void }) {
  return (
    <div role="group" aria-label={`Options of ${field.name}`} className="flex flex-wrap items-center gap-2">
      {field.options.map((option) => (
        <span key={option.id} className="flex items-center">
          <Input
            aria-label="Option" className="w-36" value={option.name} maxLength={60}
            onChange={(e) => onChange(field.options.map((o) => (o.id === option.id ? { ...o, name: e.target.value } : o)))}
          />
          <Button variant="ghost" size="icon-sm" aria-label={`Remove option ${option.name}`} onClick={() => onChange(field.options.filter((o) => o.id !== option.id))}><XIcon /></Button>
        </span>
      ))}
      <Button variant="ghost" size="sm" onClick={() => onChange([...field.options, { id: pendingId(), name: "" }])}><PlusIcon /> Add option</Button>
    </div>
  );
}
