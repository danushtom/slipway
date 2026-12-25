import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FileUpIcon } from "lucide-react";
import { useRef, useState } from "react";
import type { ReactNode } from "react";
import { Button } from "./components/ui/button";
import { Progress } from "./components/ui/progress";
import { useProject } from "./data";
import { useLeaveWarning } from "./hooks";
import { guess, prepare, readExport, send } from "./importing";
import type { Foreigners, Mapping } from "./importing";
import { SearchSelect, kindOptions, memberOptions, sprintOptions, stateOptions } from "./SearchSelect";
import type { Option } from "./SearchSelect";
import { ErrorText } from "./ui";

/** Brings in work items from Jira or Azure DevOps. The file is read right here in the
 *  browser; only the items themselves are sent. */
export function Importer() {
  const { path, project, sprints } = useProject();
  const client = useQueryClient();
  const picker = useRef<HTMLInputElement>(null);
  const [found, setFound] = useState<{ name: string; data: Foreigners } | null>(null);
  const [mapping, setMapping] = useState<Mapping | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [sent, setSent] = useState(0);
  const bring = useMutation({
    mutationFn: () => send(path, prepare(found!.data, mapping!, project.states[0]!.id), setSent),
    onSuccess: () => { setFound(null); setMapping(null); },
    onSettled: () => client.invalidateQueries(),
  });
  useLeaveWarning(bring.isPending);

  async function choose(file: File) {
    bring.reset();
    setSent(0);
    try {
      const data = readExport(await file.text());
      if (data.items.length === 0) throw new Error("There are no items in this file.");
      setFound({ name: file.name, data });
      setMapping(guess(data.items, project, sprints));
      setProblem(null);
    } catch (error) {
      setFound(null);
      setProblem(error instanceof Error ? error.message : "This file can't be read.");
    }
  }
  const total = found?.data.items.length ?? 0;
  const set = (name: keyof Mapping, word: string, value: string) => setMapping((all) => all && { ...all, [name]: { ...all[name], [word]: value } });
  return (
    <section className="mt-10 border-t pt-6">
      <h2 className="text-base font-medium">Import work items</h2>
      <p className="mb-4 max-w-3xl text-muted-foreground">From Jira, use Export, then CSV with all fields, on a search. From Azure DevOps, use Export to CSV on a query, with the columns you want to keep. An item is never brought in twice, so you can import a newer file later.</p>
      <input ref={picker} type="file" accept=".csv,text/csv" className="hidden" aria-label="Exported file" onChange={(e) => { const file = e.target.files?.[0]; e.target.value = ""; if (file) choose(file); }} />
      {problem && <ErrorText>{problem}</ErrorText>}
      {bring.isSuccess && <p role="status" className="mb-3 animate-in rounded-lg border border-primary/30 bg-primary/5 p-3 fade-in-0">{bring.data.added} {bring.data.added === 1 ? "item" : "items"} brought in{bring.data.existed > 0 && `, ${bring.data.existed} were here already`}.</p>}
      {!found || !mapping ? <Button variant="outline" onClick={() => picker.current?.click()}><FileUpIcon /> Choose a CSV file</Button> : (
        <div className="max-w-3xl animate-in space-y-5 rounded-lg border bg-card p-4 shadow-xs duration-200 fade-in-0">
          <p><span className="font-medium">{total.toLocaleString()} items</span> from {found.data.tool === "jira" ? "Jira" : "Azure DevOps"}, in {found.name}. Check what becomes what:</p>
          <Words title="Types" words={mapping.types} options={kindOptions()} onChange={(word, value) => set("types", word, value)} />
          <Words title="States" words={mapping.states} options={stateOptions(project.states)} onChange={(word, value) => set("states", word, value)} />
          <Words title="People" words={mapping.people} options={[{ value: "", label: "Unassigned" }, ...memberOptions(project.members)]} onChange={(word, value) => set("people", word, value)} />
          <Words title="Sprints" words={mapping.sprints} options={[{ value: "", label: "Backlog" }, ...sprintOptions(sprints)]} onChange={(word, value) => set("sprints", word, value)} />
          <p className="text-muted-foreground">Who or what is not matched is noted in the item's description. Attached files are not part of an export.</p>
          {bring.isPending && <div className="space-y-1.5"><Progress value={(sent / total) * 100} aria-label="Importing" /><p className="text-xs text-muted-foreground tabular-nums">{sent.toLocaleString()} of {total.toLocaleString()}</p></div>}
          {bring.isError && <ErrorText>{bring.error.message} {sent > 0 && `${sent} items were done. Import again to go on from there.`}</ErrorText>}
          <div className="flex gap-2">
            <Button pending={bring.isPending} onClick={() => bring.mutate()}>Import {total.toLocaleString()} items</Button>
            <Button variant="ghost" disabled={bring.isPending} onClick={() => { setFound(null); setMapping(null); bring.reset(); }}>Cancel</Button>
          </div>
        </div>
      )}
    </section>
  );
}

function Words({ title, words, options, onChange }: { title: string; words: Record<string, string>; options: Option[]; onChange: (word: string, value: string) => void }): ReactNode {
  const all = Object.entries(words);
  if (all.length === 0) return null;
  return (
    <div className="space-y-2">
      <h3 className="font-medium">{title}</h3>
      <ul className="grid gap-x-6 gap-y-1.5 sm:grid-cols-2">
        {all.map(([word, value]) => (
          <li key={word} className="flex items-center gap-2"><span className="min-w-0 flex-1 truncate" title={word}>{word}</span><SearchSelect label={`${word} becomes`} className="w-44 shrink-0" value={value} options={options} onChange={(next) => onChange(word, next)} /></li>
        ))}
      </ul>
    </div>
  );
}
