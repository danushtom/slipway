import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowDownIcon, ArrowUpIcon, PlusIcon, SparklesIcon, UsersIcon, XIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAi } from "../ai/api";
import { useDraft } from "../ai/Write";
import { api, projectAt, splitPath } from "../api";
import type { Condition, Definition, SavedQuery, Test } from "../api";
import { useProject } from "../data";
import { formatAgo, formatMoment, toDay } from "../dates";
import { timeZone } from "../charts";
import { ExportButton, downloadFor } from "../exporting";
import { useDebounced, useTitle } from "../hooks";
import { flatten } from "../lists";
import { LineSkeletons, LoadMore, RowSkeletons } from "../loading";
import { MultiSelect } from "../MultiSelect";
import { NOT_FINISHED, TESTS, columnsOf, fromLink, fromSaid, runnable, sortsOf, takesValue } from "../queries";
import type { Column, Said } from "../queries";
import { fromKey, toKey, useSearch, valuesOf } from "../search";
import { SearchSelect } from "../SearchSelect";
import { StateBadge } from "../states";
import { ConfirmButton, Count, Empty, ErrorText, Field, KindIcon, Modal, PRIORITIES, PageHead, Person, PriorityIcon, itemName, useCloseModal } from "../ui";
import { ItemLink } from "./FilterBar";

export function Queries() {
  const { project, path } = useProject();
  const [params, setParams] = useSearchParams();
  const queries = useQuery({ queryKey: ["queries", path], queryFn: () => api.queries(path) });
  const id = params.get("saved");
  const saved = queries.data?.find((q) => q.id === id) ?? null;
  useTitle("Queries", project.name);
  const open = (next: string | null) =>
    setParams((current) => {
      if (next) current.set("saved", next);
      else current.delete("saved");
      current.delete("where");
      return current;
    });

  if (queries.isPending) return <LineSkeletons />;
  if (queries.isError && !queries.data) return <ErrorText>{queries.error.message}</ErrorText>;
  const where = saved ? null : params.get("where");
  return <Editor key={saved?.id ?? `new ${where}`} saved={saved} start={fromLink(where)} all={queries.data ?? []} onOpen={open} />;
}

function Editor({ saved, start, all, onOpen }: { saved: SavedQuery | null; /** What a link asked for. */ start: Definition | null; all: SavedQuery[]; onOpen: (id: string | null) => void }) {
  const { me, project, path, canEdit } = useProject();
  const client = useQueryClient();
  /** What was changed here and not saved yet. Without it, others' changes show at once. */
  const [draft, setDraft] = useState<Definition | null>(null);
  const [naming, setNaming] = useState(false);
  const definition = draft ?? saved?.definition ?? start ?? NOT_FINISHED;
  const mine = !saved || saved.owner_id === me.id || project.role === "admin";
  const settle = (query: SavedQuery) => {
    client.setQueryData<SavedQuery[]>(["queries", path], (old) => old && [...old.filter((q) => q.id !== query.id), query].sort((a, b) => a.name.localeCompare(b.name)));
    setDraft(null);
    onOpen(query.id);
  };
  const update = useMutation({
    mutationFn: (part: Partial<SavedQuery>) => api.updateQuery(path, saved!.id, { name: saved!.name, shared: saved!.shared, definition, ...part }),
    onSuccess: (query) => { settle(query); toast.success("Query saved"); },
    onError: (error) => toast.error(error.message),
  });
  const create = useMutation({
    mutationFn: (body: { name: string; shared: boolean }) => api.createQuery(path, { ...body, definition }),
    onSuccess: (query) => { settle(query); toast.success(`${query.name} saved`); },
    onError: (error) => toast.error(error.message),
  });
  const remove = useMutation({
    mutationFn: () => api.deleteQuery(path, saved!.id),
    onSuccess: () => {
      onOpen(null);
      client.setQueryData<SavedQuery[]>(["queries", path], (old) => old?.filter((q) => q.id !== saved!.id));
    },
    onError: (error) => toast.error(error.message),
  });

  return (
    <>
      <PageHead title="Queries">
        <div className="flex flex-wrap items-center gap-2">
          <SearchSelect
            label="Saved query" growing className="w-60" value={saved?.id ?? ""} onChange={(id) => onOpen(id || null)}
            options={[{ value: "", label: "New query" }, ...all.map((q) => ({ value: q.id, label: q.name, icon: q.shared ? <UsersIcon aria-label="Shared" className="text-muted-foreground" /> : undefined }))]}
          />
          <ExportButton onExport={() => downloadFor(`${projectAt(path)}/search/export`, { definition: runnable(definition, project), today: toDay(new Date()), tz: timeZone() })} />
          {saved && mine && draft && <Button pending={update.isPending} onClick={() => update.mutate({})}>Save changes</Button>}
          <Button variant={saved ? "outline" : "default"} onClick={() => setNaming(true)}>{saved ? "Save as new" : "Save query"}</Button>
          {draft && <Button variant="ghost" onClick={() => setDraft(null)}>Discard</Button>}
          {saved && mine && (
            <>
              {(canEdit || saved.shared) && <Button variant="ghost" disabled={update.isPending} onClick={() => update.mutate({ shared: !saved.shared, definition: saved.definition })}>{saved.shared ? "Stop sharing" : "Share with project"}</Button>}
              <ConfirmButton label="Delete" title={`Delete ${saved.name}?`} action="Delete query" description={saved.shared ? "It disappears for everyone, and dashboards that use it will say so. Items are not affected." : "Only the query is deleted. Items are not affected."} onConfirm={() => remove.mutate()} />
            </>
          )}
        </div>
      </PageHead>
      <InWords onFound={setDraft} />
      <Builder definition={definition} onChange={setDraft} />
      <Results definition={definition} />
      {naming && (
        <Modal title="Save query" onClose={() => setNaming(false)}>
          <NameForm canShare={canEdit} name={saved ? `${saved.name} (copy)` : ""} onSave={(body) => create.mutate(body)} />
        </Modal>
      )}
    </>
  );
}

/** Turns a question into conditions, which can then be changed. */
function InWords({ onFound }: { onFound: (definition: Definition) => void }) {
  const { project, path } = useProject();
  const { org } = splitPath(path);
  const { has } = useAi(org);
  const { busy, wrong, draft } = useDraft(org);
  const [text, setText] = useState("");
  const [missing, setMissing] = useState("");
  if (!has("queries")) return null;
  async function find() {
    const said = await draft<Said>("query", { project: project.key }, text);
    if (!said) return;
    onFound(fromSaid(said, project));
    setMissing(said.missing);
  }
  return (
    <form className="mb-3 grid gap-1.5" onSubmit={(e) => { e.preventDefault(); void find(); }}>
      <div className="flex gap-2">
        <Input value={text} onChange={(e) => setText(e.target.value)} maxLength={500} aria-label="What you look for, in words" placeholder="Say what you look for, such as: urgent bugs of this sprint that nobody has yet" />
        <Button type="submit" variant="outline" pending={busy} disabled={!text.trim()}><SparklesIcon /> Find</Button>
      </div>
      {missing && !busy && <p role="status" className="animate-in text-sm text-muted-foreground duration-200 fade-in-0">{missing}</p>}
      {wrong && <ErrorText>{wrong}</ErrorText>}
    </form>
  );
}

function NameForm({ canShare, name, onSave }: { canShare: boolean; name: string; onSave: (body: { name: string; shared: boolean }) => void }) {
  const close = useCloseModal();
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    onSave({ name: String(form.get("name")), shared: form.has("shared") });
    close();
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Name"><Input name="name" defaultValue={name} required maxLength={80} /></Field>
      {canShare && <label className="flex items-center gap-2 text-sm"><input type="checkbox" name="shared" className="size-4 accent-primary" /> Share with everyone in the project</label>}
      <Button type="submit" className="justify-self-end">Save query</Button>
    </form>
  );
}

function Builder({ definition, onChange }: { definition: Definition; onChange: (definition: Definition) => void }) {
  const { project } = useProject();
  const columns = columnsOf(project);
  const { conditions } = definition;
  const set = (index: number, condition: Condition) => onChange({ ...definition, conditions: conditions.map((c, i) => (i === index ? condition : c)) });
  const sort = definition.sort ?? { field: "rank", descending: false };

  return (
    <section aria-label="Conditions" className="mb-4 grid gap-2 rounded-lg border bg-muted/30 p-3 text-sm">
      {conditions.length > 1 && (
        <div className="flex items-center gap-2">
          Items must meet
          <NativeSelect size="sm" aria-label="Items must meet" value={definition.match} onChange={(e) => onChange({ ...definition, match: e.target.value as Definition["match"] })}>
            <option value="all">all of these</option><option value="any">any of these</option>
          </NativeSelect>
        </div>
      )}
      {conditions.map((condition, i) => (
        <Row key={i} condition={condition} columns={columns} onChange={(c) => set(i, c)} onRemove={() => onChange({ ...definition, conditions: conditions.filter((_, n) => n !== i) })} />
      ))}
      {conditions.length === 0 && <p className="text-muted-foreground">No conditions, so this finds every item.</p>}
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="outline" size="sm" disabled={conditions.length >= 20} onClick={() => onChange({ ...definition, conditions: [...conditions, { field: "title", test: "contains", values: [""] }] })}><PlusIcon /> Add condition</Button>
        <span className="ml-auto flex items-center gap-2">
          Sort by
          <SearchSelect
            label="Sort by" growing size="sm" className="w-40 bg-background" value={sort.field} onChange={(field) => onChange({ ...definition, sort: { ...sort, field } })}
            options={sortsOf(project).map((s) => ({ value: s.id, label: s.label }))}
          />
          <Button variant="outline" size="icon-sm" aria-label={sort.descending ? "Highest first" : "Lowest first"} title={sort.descending ? "Highest first" : "Lowest first"} onClick={() => onChange({ ...definition, sort: { ...sort, descending: !sort.descending } })}>
            {sort.descending ? <ArrowDownIcon /> : <ArrowUpIcon />}
          </Button>
        </span>
      </div>
    </section>
  );
}

function Row(props: { condition: Condition; columns: Column[]; onChange: (condition: Condition) => void; onRemove: () => void }) {
  const { condition, columns, onChange } = props;
  const column = columns.find((c) => c.id === condition.field);
  /** Starts over with a value that suits the comparison. */
  const start = (type: Column["type"], test: Test): Condition["values"] => {
    if (!takesValue(test) || ["choice", "person", "sprint"].includes(type)) return [];
    return test === "within" ? [7] : [""];
  };
  function pickColumn(id: string) {
    const next = columns.find((c) => c.id === id)!;
    const test = TESTS[next.type][0]!.id;
    onChange({ field: id, test, values: start(next.type, test) });
  }
  function pickTest(test: Test) {
    const keep = takesValue(test) && takesValue(condition.test) && (test === "within") === (condition.test === "within");
    onChange({ ...condition, test, values: keep ? condition.values : start(column!.type, test) });
  }
  return (
    <div className="flex flex-wrap items-center gap-2">
      <SearchSelect
        label="Field" growing className="w-40 bg-background" value={condition.field} onChange={pickColumn}
        selected={{ value: condition.field, label: "Removed field" }} options={columns.map((c) => ({ value: c.id, label: c.label }))}
      />
      {column && (
        <>
          <NativeSelect aria-label="Comparison" className="bg-background" value={condition.test} onChange={(e) => pickTest(e.target.value as Test)}>
            {TESTS[column.type].map((t) => <option key={t.id} value={t.id}>{t.label}</option>)}
          </NativeSelect>
          {takesValue(condition.test) && <Value condition={condition} column={column} onChange={(values) => onChange({ ...condition, values })} />}
        </>
      )}
      <Button variant="ghost" size="icon-sm" aria-label="Remove condition" onClick={props.onRemove}><XIcon /></Button>
    </div>
  );
}

function Value({ condition, column, onChange }: { condition: Condition; column: Column; onChange: (values: Condition["values"]) => void }) {
  const { project, sprints } = useProject();
  const first = condition.values[0] ?? "";
  const number = (text: string) => onChange([text === "" ? "" : Number(text)]);
  if (condition.test === "within") return <Input type="number" min={0} max={3650} aria-label="Days" className="w-24 bg-background" value={first ?? ""} onChange={(e) => number(e.target.value)} />;
  switch (column.type) {
    case "choice":
    case "person":
    case "sprint":
      return (
        <MultiSelect
          label="Values" empty="Choose" className="max-w-80 min-w-40 bg-background" values={condition.values.map(toKey)} onChange={(keys) => onChange(keys.map(fromKey))}
          options={valuesOf(column.id, project, sprints)}
        />
      );
    case "number":
      return <Input type="number" step="any" aria-label="Value" className="w-28 bg-background" value={first ?? ""} onChange={(e) => number(e.target.value)} />;
    case "day":
    case "moment":
      return (
        <>
          {first !== "@today" && <Input type="date" aria-label="Date" className="w-40 bg-background" value={first ?? ""} onChange={(e) => onChange([e.target.value])} />}
          <label className="flex items-center gap-1.5"><input type="checkbox" className="size-4 accent-primary" checked={first === "@today"} onChange={(e) => onChange([e.target.checked ? "@today" : ""])} /> Today</label>
        </>
      );
    case "tags":
      return <Input aria-label="Tags" placeholder="web, urgent" className="w-56 bg-background" defaultValue={condition.values.join(", ")} onBlur={(e) => onChange(e.target.value.split(",").map((t) => t.trim()).filter(Boolean))} />;
    default:
      return <Input aria-label="Text" className="w-56 bg-background" value={first ?? ""} onChange={(e) => onChange([e.target.value])} />;
  }
}

function Results({ definition }: { definition: Definition }) {
  const { project, path, sprints } = useProject();
  const settled = useDebounced(definition, 300);
  const query = useSearch(path, runnable(settled, project));
  const items = flatten(query.data);
  const members = new Map(project.members.map((m) => [m.id, m]));
  const total = query.data?.pages[0]?.total;

  if (query.isError && !query.data) return <ErrorText>{query.error.message}</ErrorText>;
  return (
    <>
      <p className="mb-2 min-h-5 text-sm text-muted-foreground" role="status">{total !== undefined && <><Count value={total} /> {total === 1 ? "item" : "items"}</>}</p>
      {query.data && items.length === 0 ? <Empty>No items fit these conditions.</Empty> : (
        <div className="shrink-0 rounded-lg border">
          <Table>
            <TableHeader><TableRow>{["ID", "Title", "State", "Assignee", "Priority", "Points", "Sprint", "Last changed"].map((h) => <TableHead key={h}>{h}</TableHead>)}</TableRow></TableHeader>
            <TableBody>
              {query.isPending && <RowSkeletons />}
              {items.map((item) => (
                <TableRow key={item.number}>
                  <TableCell className="text-muted-foreground">{itemName(path, item.number)}</TableCell>
                  <TableCell className="w-2/5 min-w-72 whitespace-normal"><span className="flex items-center gap-2"><KindIcon kind={item.type} /><ItemLink number={item.number} className="min-w-0 break-words hover:underline">{item.title}</ItemLink></span></TableCell>
                  <TableCell><StateBadge id={item.state} /></TableCell>
                  <TableCell>{item.assignee_id && <Person person={members.get(item.assignee_id) ?? null} />}</TableCell>
                  <TableCell><span className="flex items-center gap-1"><PriorityIcon priority={item.priority} />{PRIORITIES[item.priority - 1]?.label}</span></TableCell>
                  <TableCell className="tabular-nums">{item.points}</TableCell>
                  <TableCell>{sprints.find((s) => s.id === item.sprint_id)?.name}</TableCell>
                  <TableCell className="text-muted-foreground" title={formatMoment(item.updated_at)}>{formatAgo(item.updated_at)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          <LoadMore query={query} skeleton={<div className="p-3"><LineSkeletons count={2} /></div>} />
        </div>
      )}
    </>
  );
}
