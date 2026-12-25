import { useMutation } from "@tanstack/react-query";
import { CheckIcon, FileUpIcon, MinusIcon, PencilLineIcon, PlusIcon, TriangleAlertIcon } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useRef, useState } from "react";
import type { DragEvent, ReactNode } from "react";
import { Button } from "./components/ui/button";
import { Progress } from "./components/ui/progress";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "./components/ui/table";
import { saveText } from "./exporting";
import { useLeaveWarning } from "./hooks";
import type { Fate, Outcome } from "./importing";
import { cn } from "./lib/utils";
import { SearchSelect } from "./SearchSelect";
import type { Table as Sheet, Target } from "./tables";
import { ErrorText, Modal } from "./ui";

/** One line of what is about to happen. */
export interface Planned extends Pick<Fate, "outcome" | "problem"> {
  label: string;
  title: string;
  changes?: Fate["changes"];
}

export interface Plan<P> {
  lines: Planned[];
  /** Whatever `send` needs to know. */
  data: P;
}

interface Props<T, P> {
  title: string;
  intro: ReactNode;
  /** What is counted, such as ["item", "items"]. */
  noun: [string, string];
  accept: string;
  multiple?: boolean;
  /** Offers to choose a whole folder too. */
  folder?: boolean;
  example?: { name: string; text: string };
  onClose: () => void;
  /** Makes sense of the files, or says why it can't. */
  read: (files: File[]) => Promise<T>;
  /** Lets people say what is what before anything is checked. */
  options?: (found: T, change: (found: T) => void) => ReactNode;
  /** Says when something is missing without which it can't go on. */
  ready?: (found: T) => string | null;
  plan: (found: T, onProgress: (share: number) => void) => Promise<Plan<P>>;
  send: (plan: Plan<P>, onProgress: (share: number) => void) => Promise<ReactNode | void>;
}

const LOOK: Record<Outcome, { label: string; icon: LucideIcon; color: string }> = {
  created: { label: "New", icon: PlusIcon, color: "text-emerald-700 bg-emerald-50" },
  changed: { label: "Changes", icon: PencilLineIcon, color: "text-sky-700 bg-sky-50" },
  same: { label: "The same", icon: CheckIcon, color: "text-neutral-600 bg-neutral-100" },
  known: { label: "Here already", icon: MinusIcon, color: "text-neutral-600 bg-neutral-100" },
  wrong: { label: "Problem", icon: TriangleAlertIcon, color: "text-amber-800 bg-amber-50" },
};
const ORDER: Outcome[] = ["wrong", "created", "changed", "same", "known"];
const SHOWN = 100;

const counted = (n: number, [one, many]: [string, string]) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

/** Brings something in from files, in steps: choose, say what is what, look at what would
 *  happen, and only then do it. */
export function ImportDialog<T, P>(props: Props<T, P>) {
  const { noun } = props;
  const [found, setFound] = useState<{ name: string; data: T } | null>(null);
  const [plan, setPlan] = useState<Plan<P> | null>(null);
  const [share, setShare] = useState(0);
  const read = useMutation({ mutationFn: async (files: File[]) => ({ name: files.length === 1 ? files[0]!.name : `${files.length} files`, data: await props.read(files) }), onSuccess: setFound });
  const check = useMutation({ mutationFn: (data: T) => props.plan(data, setShare), onMutate: () => setShare(0), onSuccess: setPlan });
  const send = useMutation({ mutationFn: (ready: Plan<P>) => props.send(ready, setShare), onMutate: () => setShare(0) });
  useLeaveWarning(send.isPending);
  const missing = found && props.ready?.(found.data);
  const count = (outcome: Outcome) => plan?.lines.filter((line) => line.outcome === outcome).length ?? 0;
  const due = count("created") + count("changed");

  let content: ReactNode;
  if (send.isSuccess) {
    const parts = [count("created") && `${count("created").toLocaleString()} new`, count("changed") && `${count("changed").toLocaleString()} changed`].filter(Boolean);
    content = (
      <>
        <p role="status" className="flex animate-in items-center gap-3 rounded-lg border border-primary/30 bg-primary/5 p-4 duration-200 fade-in-0 zoom-in-95">
          <span className="grid size-8 shrink-0 place-items-center rounded-full bg-primary text-primary-foreground"><CheckIcon className="size-4" /></span>
          <span><span className="font-medium">All done.</span> {parts.join(", ")}.</span>
        </p>
        {send.data}
        <Button className="justify-self-end" onClick={props.onClose}>Close</Button>
      </>
    );
  } else if (plan) {
    content = (
      <>
        <Outcomes lines={plan.lines} />
        {send.isPending && <Working share={share} label={`Importing ${noun[1]}`} />}
        {send.isError && <ErrorText>{send.error.message} What came in before that is kept. You can go on from there.</ErrorText>}
        <div className="sticky -bottom-5 -mx-5 -mb-5 flex flex-wrap items-center justify-end gap-2 bg-background/95 px-5 py-4">
          {count("wrong") > 0 && due > 0 && <p className="mr-auto text-muted-foreground">{counted(count("wrong"), noun)} with a problem will be left out.</p>}
          <Button variant="ghost" disabled={send.isPending} onClick={() => { setPlan(null); send.reset(); }}>Back</Button>
          <Button disabled={due === 0} pending={send.isPending} onClick={() => send.mutate(plan)}>{due === 0 ? "Nothing to import" : send.isError ? "Go on" : `Import ${counted(due, noun)}`}</Button>
        </div>
      </>
    );
  } else if (found) {
    content = (
      <>
        <p className="text-muted-foreground">From <span className="font-medium text-foreground">{found.name}</span></p>
        {props.options?.(found.data, (data) => setFound({ ...found, data }))}
        {check.isPending && <Working share={share} label="Checking" />}
        {check.isError && <ErrorText>{check.error.message}</ErrorText>}
        <div className="sticky -bottom-5 -mx-5 -mb-5 flex flex-wrap items-center justify-end gap-2 bg-background/95 px-5 py-4">
          {missing && <p className="mr-auto text-amber-800">{missing}</p>}
          <Button variant="ghost" disabled={check.isPending} onClick={() => { setFound(null); check.reset(); }}>Other file</Button>
          <Button disabled={!!missing} pending={check.isPending} onClick={() => check.mutate(found.data)}>See what would change</Button>
        </div>
      </>
    );
  } else {
    content = (
      <>
        <div className="text-muted-foreground">{props.intro}</div>
        <DropZone {...props} busy={read.isPending} onFiles={(files) => read.mutate(files)} />
        {read.isError && <ErrorText>{read.error.message}</ErrorText>}
        {props.example && <p className="text-muted-foreground">Not sure what it should look like? <button type="button" className="text-primary underline underline-offset-2" onClick={() => saveText(`\uFEFF${props.example!.text}`, props.example!.name)}>Download an example</button>, fill it in and bring it back.</p>}
      </>
    );
  }
  return <Modal wide title={props.title} onClose={props.onClose}><div className="grid min-w-0 gap-4 text-sm">{content}</div></Modal>;
}

function DropZone({ accept, multiple, folder, busy, onFiles }: { accept: string; multiple?: boolean; folder?: boolean; busy: boolean; onFiles: (files: File[]) => void }) {
  const picker = useRef<HTMLInputElement>(null);
  const folderPicker = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const take = (list: FileList | null) => { if (list?.length) onFiles(multiple ? [...list] : [list[0]!]); };
  const onChange = (event: { target: HTMLInputElement }) => {
    const files = event.target.files && [...event.target.files];
    event.target.value = "";
    if (files?.length) onFiles(files);
  };
  function drop(event: DragEvent) {
    event.preventDefault();
    setOver(false);
    take(event.dataTransfer.files);
  }
  return (
    <div
      onDragOver={(e) => { e.preventDefault(); setOver(true); }} onDragLeave={() => setOver(false)} onDrop={drop}
      className={cn("grid justify-items-center gap-3 rounded-xl border-2 border-dashed p-8 transition-colors", over && "border-primary bg-primary/5")}
    >
      <FileUpIcon className={cn("size-8 text-muted-foreground/60 transition-transform", over && "-translate-y-1 text-primary")} aria-hidden="true" />
      <div className="flex flex-wrap justify-center gap-2">
        <Button pending={busy} onClick={() => picker.current?.click()}>{multiple ? "Choose files" : "Choose a file"}</Button>
        {folder && <Button variant="outline" disabled={busy} onClick={() => folderPicker.current?.click()}>Choose a folder</Button>}
      </div>
      <p className="text-muted-foreground">or drop {multiple ? "them" : "it"} here</p>
      <input ref={picker} type="file" accept={accept} multiple={multiple} className="hidden" aria-label="File to import" onChange={onChange} />
      {folder && <input ref={(input) => { folderPicker.current = input; if (input) input.webkitdirectory = true; }} type="file" className="hidden" aria-label="Folder to import" onChange={onChange} />}
    </div>
  );
}

function Working({ share, label }: { share: number; label: string }) {
  return <Progress value={Math.max(4, share * 100)} aria-label={label} />;
}

const sayValue = (value: string | null) => value ?? "nothing";

/** What would happen, with problems first. */
function Outcomes({ lines }: { lines: Planned[] }) {
  const counts = ORDER.map((outcome) => ({ outcome, count: lines.filter((line) => line.outcome === outcome).length })).filter((c) => c.count > 0);
  const [chosen, setChosen] = useState<Outcome | null>(null);
  const shown = chosen ?? counts[0]?.outcome;
  const some = lines.filter((line) => line.outcome === shown);
  return (
    <div className="grid min-w-0 gap-3">
      <div role="group" aria-label="Show" className="flex flex-wrap gap-2">
        {counts.map(({ outcome, count }) => {
          const { label, icon: Icon, color } = LOOK[outcome];
          return (
            <Button key={outcome} variant={outcome === shown ? "secondary" : "outline"} size="sm" aria-pressed={outcome === shown} onClick={() => setChosen(outcome)}>
              <span className={cn("grid size-5 place-items-center rounded-full", color)}><Icon className="size-3" /></span> {label} <span className="tabular-nums">{count.toLocaleString()}</span>
            </Button>
          );
        })}
      </div>
      <ul key={shown} aria-label={shown && LOOK[shown].label} className="max-h-[45dvh] animate-in divide-y overflow-y-auto rounded-lg border duration-150 fade-in-0">
        {some.slice(0, SHOWN).map((line, i) => (
          <li key={i} className="grid gap-0.5 px-3 py-2">
            <span className="flex min-w-0 items-baseline gap-2"><span className="shrink-0 text-xs text-muted-foreground">{line.label}</span><span className="min-w-0 truncate font-medium">{line.title}</span></span>
            {line.problem && <span className="break-words text-amber-800">{line.problem}</span>}
            {line.changes?.map((change) => (
              <span key={change.field} className="break-words text-muted-foreground"><span className="capitalize">{change.field}</span>{change.from === null && change.to === null ? " is different" : <>: {sayValue(change.from)} → <span className="text-foreground">{sayValue(change.to)}</span></>}</span>
            ))}
          </li>
        ))}
        {some.length > SHOWN && <li className="px-3 py-2 text-muted-foreground">and {(some.length - SHOWN).toLocaleString()} more</li>}
      </ul>
    </div>
  );
}

/** Says what each column of a table holds, with a look at what is in it. */
export function Columns({ table, columns, targets, onChange }: { table: Sheet; columns: (string | null)[]; targets: Target[]; onChange: (columns: (string | null)[]) => void }) {
  const options = [{ value: "", label: "Leave out" }, ...targets.map((t) => ({ value: t.id, label: t.label }))];
  // A target can only come from one column.
  const choose = (index: number, id: string) => onChange(columns.map((old, i) => (i === index ? id || null : old === id ? null : old)));
  return (
    <div className="rounded-lg border">
      <Table>
        <TableHeader><TableRow><TableHead>Column in the file</TableHead><TableHead>Such as</TableHead><TableHead className="w-48">Becomes</TableHead></TableRow></TableHeader>
        <TableBody>
          {table.head.map((name, i) => {
            const example = table.rows.find((row) => row.cells[i]?.trim())?.cells[i]?.trim() ?? "";
            return (
              <TableRow key={i} className={cn(columns[i] === null && "text-muted-foreground")}>
                <TableCell className="max-w-40 truncate font-medium" title={name}>{name || `Column ${i + 1}`}</TableCell>
                <TableCell className="max-w-56 truncate text-muted-foreground" title={example.slice(0, 500)}>{example}</TableCell>
                <TableCell><SearchSelect label={`${name || `Column ${i + 1}`} becomes`} size="sm" className="w-full" value={columns[i] ?? ""} options={options} onChange={(id) => choose(i, id)} /></TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
    </div>
  );
}
