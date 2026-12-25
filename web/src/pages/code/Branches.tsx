import { useMutation, useQueryClient } from "@tanstack/react-query";
import { GitBranchIcon, GitBranchPlusIcon, ShieldCheckIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { code } from "../../code";
import type { Versions } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { useGlide, useReveal, useTitle } from "../../hooks";
import { ListSkeletons, LoadMore } from "../../loading";
import { changeNow } from "../../pending";
import { ConfirmButton, Empty, ErrorText, Field, Modal, useCloseModal } from "../../ui";
import { GettingStarted, useRepo, useVersions } from "./CodeShell";
import { VersionSelect, spotLink } from "./Files";

export function Branches() {
  const { path, canEdit } = useProject();
  const repo = useRepo();
  const client = useQueryClient();
  const versions = useVersions(repo.name);
  const [search, setSearch] = useState("");
  const [creating, setCreating] = useState(false);
  const list = useGlide<HTMLUListElement>();
  const text = search.trim().toLowerCase();
  const found = (versions.data?.branches ?? []).filter((b) => b.name.toLowerCase().includes(text));
  const { shown, query } = useReveal(found.toSorted((a, b) => Number(b.name === repo.default_branch) - Number(a.name === repo.default_branch)));
  const queryKey = ["code", path, repo.name, "versions"];
  const remove = useMutation({
    mutationFn: (name: string) => code.deleteBranch(path, repo.name, name),
    onMutate: (name) => changeNow<Versions>(client, queryKey, (all) => ({ ...all, branches: all.branches.filter((b) => b.name !== name) })),
    onError: (error, _name, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });
  useTitle("Branches", repo.name);
  if (versions.isPending) return <ListSkeletons />;
  if (!versions.data) return <ErrorText>{versions.error.message}</ErrorText>;
  if (versions.data.branches.length === 0) return <GettingStarted repo={repo} />;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Input type="search" className="sm:max-w-xs" aria-label="Search branches" placeholder="Search branches" value={search} onChange={(e) => setSearch(e.target.value)} />
        {canEdit && <Button className="ml-auto" onClick={() => setCreating(true)}><GitBranchPlusIcon /> New branch</Button>}
      </div>
      {shown.length === 0 && <Empty>No branch matches “{search.trim()}”.</Empty>}
      <ul ref={list} className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {shown.map((branch) => {
          const isDefault = branch.name === repo.default_branch;
          return (
            <li key={branch.name} className="flex flex-wrap items-center gap-x-3 gap-y-1 bg-card px-3 py-2.5 transition-colors hover:bg-muted/40">
              <GitBranchIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
              <span className="grid min-w-48 flex-1">
                <span className="flex flex-wrap items-center gap-2">
                  <Link to={`../files${spotLink({ version: branch.name })}`} relative="path" className="font-medium break-all hover:underline">{branch.name}</Link>
                  {isDefault && <Badge variant="secondary">Default</Badge>}
                  {branch.protected && <Badge variant="outline" className="font-normal" title="Changes go through a pull request"><ShieldCheckIcon className="text-primary" /> Protected</Badge>}
                </span>
                <span className="truncate text-xs text-muted-foreground"><time dateTime={branch.updated_at} title={formatMoment(branch.updated_at)}>{formatAgo(branch.updated_at)}</time>, {branch.subject}</span>
              </span>
              {!isDefault && (
                <span className="text-xs text-muted-foreground tabular-nums" title={`Compared with ${repo.default_branch}`}>
                  {branch.ahead === 0 && branch.behind === 0 ? "Up to date" : [branch.ahead > 0 && `${branch.ahead} ahead`, branch.behind > 0 && `${branch.behind} behind`].filter(Boolean).join(", ")}
                </span>
              )}
              {canEdit && !isDefault && (
                <span className="flex items-center">
                  {branch.ahead > 0 && <Button asChild variant="ghost" size="sm"><Link to={`../pulls/new?source=${encodeURIComponent(branch.name)}`} relative="path">Open pull request</Link></Button>}
                  {!branch.protected && (
                    <ConfirmButton
                      label="Delete" title={`Delete ${branch.name}?`} action="Delete branch" onConfirm={() => remove.mutate(branch.name)}
                      description={branch.ahead ? `It has ${branch.ahead} ${branch.ahead === 1 ? "commit" : "commits"} that ${repo.default_branch} does not have. Unless they are in a pull request, they are lost.` : `Everything in it is in ${repo.default_branch} too.`}
                    />
                  )}
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <LoadMore query={query} skeleton={null} />
      {creating && <Modal title="New branch" onClose={() => setCreating(false)}><NewBranchForm /></Modal>}
    </div>
  );
}

function NewBranchForm() {
  const { path } = useProject();
  const repo = useRepo();
  const client = useQueryClient();
  const close = useCloseModal();
  const [from, setFrom] = useState(repo.default_branch);
  const create = useMutation({
    mutationFn: (name: string) => code.createBranch(path, repo.name, { name, from }),
    onSuccess: (_none, name) => {
      client.invalidateQueries({ queryKey: ["code", path, repo.name] });
      toast.success(`${name} created`);
      close();
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    create.mutate(String(new FormData(event.currentTarget).get("name")).trim());
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Name"><Input name="name" required maxLength={200} placeholder="feature/better-search" autoComplete="off" spellCheck={false} /></Field>
      <Field label="Starts from"><VersionSelect value={from} onChange={setFrom} label="Starts from" /></Field>
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={create.isPending}>Create branch</Button>
    </form>
  );
}
