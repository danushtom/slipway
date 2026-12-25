import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { GitBranchPlusIcon, GitCommitHorizontalIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import type { ItemDetail } from "./api";
import { splitPath } from "./api";
import { branchFor, code, shortSha } from "./code";
import type { Repo } from "./code";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { useProject } from "./data";
import { formatAgo, formatMoment } from "./dates";
import { PullIcon } from "./PullIcon";
import { SearchSelect } from "./SearchSelect";
import { ErrorText, Field, Modal, useCloseModal } from "./ui";
import { useRepos } from "./useRepos";

/** Commits and pull requests that belong to an item. Shown only where there is code. */
export function ItemCode({ item }: { item: ItemDetail }) {
  const { path, canEdit } = useProject();
  const [branching, setBranching] = useState(false);
  const repos = useRepos();
  const links = useQuery({ queryKey: ["item-code", path, item.number], queryFn: () => code.itemCode(path, item.number), enabled: !!repos.data?.length });
  if (!repos.data?.length) return null;
  const { commits = [], pulls = [] } = links.data ?? {};
  if (!canEdit && commits.length + pulls.length === 0) return null;
  const base = `/o/${path.replace("/", "/p/")}/code`;
  return (
    <section>
      <div className="mb-2 flex items-center justify-between gap-2">
        <h3 className="font-medium">Code</h3>
        {canEdit && <Button variant="outline" size="sm" onClick={() => setBranching(true)}><GitBranchPlusIcon /> Create branch</Button>}
      </div>
      <ul className="divide-y rounded-lg border empty:hidden">
        {pulls.map((pull) => (
          <li key={`${pull.repo}!${pull.number}`} className="flex items-center gap-2 px-3 py-2">
            <PullIcon pull={pull} />
            <Link to={`${base}/${pull.repo}/pulls/${pull.number}`} className="min-w-0 flex-1 truncate hover:underline">{pull.title}</Link>
            <span className="shrink-0 text-xs text-muted-foreground">{pull.repo} !{pull.number}</span>
          </li>
        ))}
        {commits.map((commit) => (
          <li key={`${commit.repo}:${commit.sha}`} className="flex items-center gap-2 px-3 py-2">
            <GitCommitHorizontalIcon className="size-4 shrink-0 text-muted-foreground" aria-label="Commit" />
            <Link to={`${base}/${commit.repo}/commits/${commit.sha}`} className="min-w-0 flex-1 truncate hover:underline" title={`${commit.author}, ${formatMoment(commit.at)}`}>{commit.title}</Link>
            <span className="shrink-0 text-xs text-muted-foreground"><code>{shortSha(commit.sha)}</code> {formatAgo(commit.at)}</span>
          </li>
        ))}
      </ul>
      {links.data && commits.length + pulls.length === 0 && (
        <p className="rounded-lg border border-dashed p-3 text-center text-muted-foreground">Name {splitPath(path).key}-{item.number} in a commit to see it here</p>
      )}
      {branching && <Modal title="Create a branch" onClose={() => setBranching(false)}><BranchForm item={item} repos={repos.data} /></Modal>}
    </section>
  );
}

function BranchForm({ item, repos }: { item: ItemDetail; repos: Repo[] }) {
  const { path } = useProject();
  const client = useQueryClient();
  const close = useCloseModal();
  const [name, setName] = useState(repos[0]!.name);
  const repo = repos.find((r) => r.name === name) ?? repos[0]!;
  const create = useMutation({
    mutationFn: (branch: string) => code.createBranch(path, repo.name, { name: branch, from: repo.default_branch }),
    onSuccess: (_none, branch) => {
      client.invalidateQueries({ queryKey: ["code", path, repo.name] });
      toast.success("Branch created", { description: `git fetch && git switch ${branch}`, duration: 10_000 });
      close();
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    create.mutate(String(new FormData(event.currentTarget).get("branch")).trim());
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Repository"><SearchSelect label="Repository" value={repo.name} onChange={setName} options={repos.map((r) => ({ value: r.name, label: r.name }))} /></Field>
      <Field label="Branch"><Input name="branch" required maxLength={200} defaultValue={branchFor(splitPath(path).key, item.number, item.title)} className="font-mono text-xs" spellCheck={false} /></Field>
      <p className="text-muted-foreground">Starts from {repo.default_branch}. A pull request from it is linked to this item.</p>
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={create.isPending}>Create branch</Button>
    </form>
  );
}
