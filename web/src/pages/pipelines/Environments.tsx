import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { PlusIcon, RocketIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useProject } from "../../data";
import { formatAgo } from "../../dates";
import { useTitle } from "../../hooks";
import { ListSkeletons } from "../../loading";
import { MultiSelect } from "../../MultiSelect";
import { runs } from "../../runs";
import type { Environment } from "../../runs";
import { RunIcon } from "../../RunStatus";
import { memberOptions } from "../../SearchSelect";
import { ConfirmButton, Empty, ErrorText, Field, Modal, Person, useCloseModal } from "../../ui";

export function Environments() {
  const { path, project } = useProject();
  const client = useQueryClient();
  const queryKey = ["environments", path];
  const query = useQuery({ queryKey, queryFn: () => runs.environments(path) });
  const [editing, setEditing] = useState<Environment | "new" | null>(null);
  const isAdmin = project.role === "admin";
  const remove = useMutation({
    mutationFn: (name: string) => runs.deleteEnvironment(path, name),
    onSuccess: () => { for (const name of ["environments", "secrets"]) client.invalidateQueries({ queryKey: [name, path] }); },
    onError: (error) => toast.error(error.message),
  });
  useTitle("Environments", project.name);
  if (query.isPending) return <ListSkeletons />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <p className="flex-1 text-muted-foreground">Places that jobs deliver to. A job names one with <code>environment:</code>.</p>
        {isAdmin && <Button onClick={() => setEditing("new")}><PlusIcon /> New environment</Button>}
      </div>
      {query.data.length === 0 && <Empty>No environments yet. One appears by itself when a job first names it.</Empty>}
      <ul className="grid gap-3 md:grid-cols-2 xl:grid-cols-3">
        {query.data.map((environment) => (
          <li key={environment.name} className="flex flex-col gap-3 rounded-lg border bg-card p-4 shadow-xs">
            <div className="flex items-center gap-2">
              <RocketIcon className="size-4 text-primary" aria-hidden="true" /><h2 className="flex-1 truncate font-medium">{environment.name}</h2>
              {isAdmin && <Button variant="ghost" size="sm" onClick={() => setEditing(environment)}>Change</Button>}
              {isAdmin && <ConfirmButton label="Delete" title={`Delete ${environment.name}?`} action="Delete environment" description="Its secrets are deleted with it. Jobs that name it will no longer need approval." onConfirm={() => remove.mutate(environment.name)} />}
            </div>
            <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
              {environment.approvers.length > 0
                ? <>Approved by {environment.approvers.map((id) => <Person key={id} size="xs" person={project.members.find((m) => m.id === id) ?? null} />)}</>
                : "No approval needed"}
              {environment.branches.length > 0 && <span>only from <code>{environment.branches.join(", ")}</code></span>}
            </div>
            {environment.deployments.length === 0
              ? <p className="text-xs text-muted-foreground">Nothing was sent here yet.</p>
              : (
                <ul className="space-y-1.5 border-t pt-3">
                  {environment.deployments.map((d) => (
                    <li key={`${d.run}-${d.job}`} className="flex items-center gap-2 text-xs">
                      <RunIcon status={d.status} className="size-3.5" /><Link to={`../${d.run}?job=${encodeURIComponent(d.job)}`} relative="path" className="flex-1 truncate hover:underline">#{d.run} {d.job}</Link>
                      {d.at && <span className="text-muted-foreground">{formatAgo(d.at)}</span>}
                    </li>
                  ))}
                </ul>
              )}
          </li>
        ))}
      </ul>
      {editing && <Modal title={editing === "new" ? "New environment" : `Change ${editing.name}`} onClose={() => setEditing(null)}><EnvironmentForm old={editing === "new" ? null : editing} /></Modal>}
    </div>
  );
}

function EnvironmentForm({ old }: { old: Environment | null }) {
  const { path, project } = useProject();
  const client = useQueryClient();
  const close = useCloseModal();
  const [approvers, setApprovers] = useState(old?.approvers ?? []);
  const save = useMutation({
    mutationFn: (environment: Pick<Environment, "name" | "approvers" | "branches">) => runs.setEnvironment(path, environment),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["environments", path] });
      close();
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const branches = String(form.get("branches")).split(",").map((b) => b.trim()).filter(Boolean);
    save.mutate({ name: old?.name ?? String(form.get("name")).trim(), approvers, branches });
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      {!old && <Field label="Name"><Input name="name" required maxLength={60} pattern="[A-Za-z0-9][A-Za-z0-9._\-]*" title="Letters, digits, hyphens, dots and underscores" placeholder="production" autoComplete="off" /></Field>}
      <Field label="Who has to approve?"><MultiSelect label="Approvers" empty="Nobody, jobs go right away" values={approvers} onChange={setApprovers} options={memberOptions(project.members)} /></Field>
      <Field label="Only from these branches (optional, comma-separated)"><Input name="branches" defaultValue={old?.branches.join(", ")} placeholder="main, release/*" className="font-mono text-xs" spellCheck={false} /></Field>
      <p className="text-muted-foreground">One yes from any approver is enough.</p>
      {save.isError && <ErrorText>{save.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={save.isPending}>Save environment</Button>
    </form>
  );
}
