import { ChevronRightIcon, MessageSquarePlusIcon } from "lucide-react";
import { Fragment, useState } from "react";
import type { ReactNode } from "react";
import { Badge } from "./components/ui/badge";
import { Button } from "./components/ui/button";
import { numbered } from "./code";
import type { DiffLine, FileDiff, Place } from "./code";
import { cn } from "./lib/utils";

/** Files with more changed lines than this start folded. */
const LONG = 600;

/** What a pull request adds to a diff: comments below lines, and a way to write one. */
export interface Annotations {
  below: (place: Place) => ReactNode;
  onComment?: (place: Place) => void;
}

const STATUS = { added: "Added", deleted: "Deleted", renamed: "Renamed", changed: null };

export function DiffStats({ files }: { files: FileDiff[] }) {
  const sum = (name: "additions" | "deletions") => files.reduce((total, file) => total + file[name], 0);
  return (
    <p className="text-muted-foreground">
      {files.length} {files.length === 1 ? "file" : "files"} changed <Counts additions={sum("additions")} deletions={sum("deletions")} />
    </p>
  );
}

function Counts({ additions, deletions }: { additions: number; deletions: number }) {
  return (
    <span className="font-mono text-xs tabular-nums">
      <span className="text-emerald-700">+{additions}</span> <span className="text-red-700">−{deletions}</span>
    </span>
  );
}

export function Diff({ files, cut, annotations }: { files: FileDiff[]; cut: boolean; annotations?: Annotations }) {
  return (
    <div className="space-y-4">
      <DiffStats files={files} />
      {files.map((file) => <FilePart key={`${file.old_path}:${file.path}`} file={file} annotations={annotations} />)}
      {cut && <p className="rounded-lg border border-dashed p-4 text-center text-muted-foreground">There are more changes than can be shown here. Fetch the branch to see all of them.</p>}
    </div>
  );
}

function FilePart({ file, annotations }: { file: FileDiff; annotations?: Annotations }) {
  const long = file.additions + file.deletions > LONG;
  const [open, setOpen] = useState(!long);
  return (
    <section aria-label={file.path} className="overflow-clip rounded-lg border">
      <h3 className={cn("sticky -top-4 z-10 flex items-center gap-2 bg-muted/90 px-2 py-1.5 backdrop-blur", open && "border-b")}>
        <Button variant="ghost" size="icon-xs" aria-expanded={open} aria-label={open ? "Fold" : "Unfold"} onClick={() => setOpen(!open)}>
          <ChevronRightIcon className={cn("transition-transform", open && "rotate-90")} />
        </Button>
        <span className="min-w-0 flex-1 truncate font-mono text-xs" title={file.path}>{file.old_path && <span className="text-muted-foreground">{file.old_path} → </span>}{file.path}</span>
        {STATUS[file.status] && <Badge variant="outline" className="bg-background font-normal">{STATUS[file.status]}</Badge>}
        <Counts {...file} />
      </h3>
      {open ? <Lines file={file} annotations={annotations} /> : long && (
        <p className="p-3 text-center"><Button variant="ghost" size="sm" onClick={() => setOpen(true)}>Show {(file.additions + file.deletions).toLocaleString()} changed lines</Button></p>
      )}
    </section>
  );
}

const TONES = { "+": "bg-emerald-50", "-": "bg-red-50", " ": "", "\\": "text-muted-foreground" };

function Lines({ file, annotations }: { file: FileDiff; annotations?: Annotations }) {
  if (file.binary) return <p className="p-4 text-center text-muted-foreground">This file is not text, so its changes can't be shown.</p>;
  if (file.hunks.length === 0) return <p className="p-4 text-center text-muted-foreground">{file.status === "renamed" ? "Renamed without other changes." : "Nothing in it."}</p>;
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse font-mono text-xs leading-5">
        <tbody>
          {file.hunks.map((hunk, i) => (
            <Fragment key={i}>
              {i > 0 && <tr aria-hidden="true" className="bg-muted/50 text-muted-foreground"><td colSpan={3} className="px-3">⋯</td></tr>}
              {numbered(hunk).map((line, n) => <Line key={n} line={line} file={file} annotations={annotations} />)}
            </Fragment>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Line({ line, file, annotations }: { line: DiffLine; file: FileDiff; annotations?: Annotations }) {
  const old = line.new === null;
  const number = line.new ?? line.old;
  const place: Place | null = number === null || line.kind === "\\" ? null : { path: file.path, old, line: number, text: line.text };
  const below = place && annotations?.below(place);
  const gutter = "w-px px-2 text-right align-top text-muted-foreground tabular-nums select-none";
  return (
    <>
      <tr className={cn("group", TONES[line.kind])}>
        <td className={gutter}>{line.old}</td>
        <td className={cn(gutter, "relative border-r")}>
          {line.new}
          {place && annotations?.onComment && (
            <Button
              size="icon-xs" aria-label={`Comment on line ${number}`} onClick={() => annotations.onComment!(place)}
              className="absolute top-0 -right-3 z-1 size-5 scale-75 rounded-md opacity-0 transition group-hover:scale-100 group-hover:opacity-100 focus-visible:scale-100 focus-visible:opacity-100"
            >
              <MessageSquarePlusIcon />
            </Button>
          )}
        </td>
        <td className="pr-4 pl-4 whitespace-pre">
          <span aria-hidden="true" className="inline-block w-3 text-muted-foreground select-none">{line.kind.trim()}</span>
          {line.kind !== " " && line.kind !== "\\" && <span className="sr-only">{line.kind === "+" ? "Added: " : "Removed: "}</span>}
          {line.text}
        </td>
      </tr>
      {below && <tr><td colSpan={3} className="border-y bg-background p-3 font-sans text-sm leading-normal whitespace-normal"><div className="sticky left-3 max-w-3xl">{below}</div></td></tr>}
    </>
  );
}
