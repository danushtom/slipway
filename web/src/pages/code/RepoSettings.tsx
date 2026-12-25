import { useMutation, useQueryClient } from "@tanstack/react-query";
import { PlusIcon, ShieldCheckIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { code } from "../../code";
import type { BranchRule, Repo } from "../../code";
import { useProject } from "../../data";
import { useTitle } from "../../hooks";
import { changeNow } from "../../pending";
import { formatSize } from "../../sizes";
import { ConfirmButton, Field } from "../../ui";
import { useRepo } from "./CodeShell";
import { VersionSelect } from "./Files";

const NEW_RULE: BranchRule = { branch: "", approvals: 1, needs_item: false, needs_resolved: true, reset_on_push: false, needs_run: false };
const SWITCHES: [keyof Pick<BranchRule, "needs_run" | "needs_item" | "needs_resolved" | "reset_on_push">, string][] = [
  ["needs_run", "Pipeline passed"],
  ["needs_resolved", "All code comments resolved"],
  ["needs_item", "Linked to a work item"],
  ["reset_on_push", "Ask for approval again after new commits"],
];

export function RepoSettings() {
  const { path, project } = useProject();
  const repo = useRepo();
  const client = useQueryClient();
  const navigate = useNavigate();
  const queryKey = ["repos", path];
  const save = useMutation({
    mutationFn: (change: Partial<Pick<Repo, "description" | "default_branch" | "rules">>) => code.updateRepo(path, repo.name, change),
    onMutate: (change) => changeNow<Repo[]>(client, queryKey, (all) => all.map((r) => (r.name === repo.name ? { ...r, ...change } : r))),
    onSuccess: () => toast.success("Repository saved"),
    onError: (error, _change, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => {
      for (const name of ["repos", "code", "pull"]) client.invalidateQueries({ queryKey: [name, path] });
    },
  });
  const remove = useMutation({
    mutationFn: () => code.deleteRepo(path, repo.name),
    onSuccess: () => {
      navigate(`/o/${path.replace("/", "/p/")}/code`);
      client.setQueryData<Repo[]>(queryKey, (all) => all?.filter((r) => r.name !== repo.name));
      toast.success(`${repo.name} deleted`);
    },
    onError: (error) => toast.error(error.message),
  });
  useTitle("Settings", repo.name);
  if (project.role !== "admin") return <p>Only admins can change these settings.</p>;
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    save.mutate({ description: String(new FormData(event.currentTarget).get("description")) });
  }
  return (
    <div className="space-y-10">
      <section className="grid max-w-md gap-4">
        <form className="grid gap-4" onSubmit={onSubmit}>
          <Field label="Description (optional)"><Input name="description" defaultValue={repo.description} maxLength={300} /></Field>
          <Button type="submit" variant="outline" className="justify-self-start">Save description</Button>
        </form>
        <Field label="Default branch"><VersionSelect tags={false} label="Default branch" value={repo.default_branch} onChange={(default_branch) => save.mutate({ default_branch })} /></Field>
      </section>
      <Rules key={JSON.stringify(repo.rules)} rules={repo.rules} suggested={repo.default_branch} onSave={(rules) => save.mutate({ rules })} />
      <section className="border-t pt-6">
        <h2 className="text-base font-medium">Delete this repository</h2>
        <p className="mb-3 text-muted-foreground">It takes up {formatSize(repo.size)}. Its history and pull requests are deleted with it.</p>
        <ConfirmButton label="Delete repository" title={`Delete ${repo.name}?`} action="Delete repository" typeToConfirm={repo.name} busy={remove.isPending} description="All its code, branches and pull requests are deleted for everyone. This can't be undone." onConfirm={() => remove.mutate()} />
      </section>
    </div>
  );
}

function Rules({ rules, suggested, onSave }: { rules: BranchRule[]; suggested: string; onSave: (rules: BranchRule[]) => void }) {
  const [draft, setDraft] = useState(rules);
  const changed = JSON.stringify(draft) !== JSON.stringify(rules);
  const set = (index: number, change: Partial<BranchRule>) => setDraft(draft.map((rule, i) => (i === index ? { ...rule, ...change } : rule)));
  return (
    <section className="border-t pt-6">
      <h2 className="text-base font-medium">Protected branches</h2>
      <p className="mb-4 text-muted-foreground">Nobody can push to these. Changes go through a pull request that meets what you ask for here.</p>
      <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); onSave(draft); }}>
        {draft.map((rule, i) => (
          <fieldset key={i} className="flex animate-in flex-wrap items-end gap-x-5 gap-y-3 rounded-lg border bg-card p-3 shadow-xs duration-150 fade-in-0">
            <legend className="sr-only">Rule for {rule.branch || "a branch"}</legend>
            <ShieldCheckIcon className="mb-2 size-4 text-primary" aria-hidden="true" />
            <Field label="Branch, or folder/*"><Input required className="w-48 font-mono text-xs" value={rule.branch} onChange={(e) => set(i, { branch: e.target.value })} placeholder="release/*" spellCheck={false} /></Field>
            <Field label="Approvals"><NativeSelect value={rule.approvals} onChange={(e) => set(i, { approvals: Number(e.target.value) })}>{[0, 1, 2, 3, 4, 5].map((n) => <option key={n} value={n}>{n || "None"}</option>)}</NativeSelect></Field>
            <div className="flex flex-wrap gap-x-5 gap-y-2 pb-1.5">
              {SWITCHES.map(([name, label]) => <label key={name} className="flex items-center gap-2"><input type="checkbox" className="size-4 accent-primary" checked={rule[name]} onChange={(e) => set(i, { [name]: e.target.checked })} /> {label}</label>)}
            </div>
            <Button variant="ghost" size="sm" className="ml-auto text-destructive hover:text-destructive" onClick={() => setDraft(draft.filter((_, n) => n !== i))}>Remove</Button>
          </fieldset>
        ))}
        <div className="flex gap-2">
          <Button variant="outline" onClick={() => setDraft([...draft, { ...NEW_RULE, branch: draft.some((r) => r.branch === suggested) ? "" : suggested }])}><PlusIcon /> Protect a branch</Button>
          {changed && <Button type="submit" className="animate-in fade-in-0">Save rules</Button>}
          {changed && <Button variant="ghost" onClick={() => setDraft(rules)}>Discard</Button>}
        </div>
      </form>
    </section>
  );
}
