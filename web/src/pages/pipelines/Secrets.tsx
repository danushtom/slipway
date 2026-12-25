import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { KeyRoundIcon } from "lucide-react";
import type { FormEvent } from "react";
import { useState } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { useProject } from "../../data";
import { formatAgo } from "../../dates";
import { useGlide, useTitle } from "../../hooks";
import { ListSkeletons } from "../../loading";
import { changeNow } from "../../pending";
import { runs } from "../../runs";
import type { Secret } from "../../runs";
import { SearchSelect } from "../../SearchSelect";
import { ConfirmButton, Empty, ErrorText, Field } from "../../ui";

export function Secrets() {
  const { path, project } = useProject();
  const client = useQueryClient();
  const queryKey = ["secrets", path];
  const isAdmin = project.role === "admin";
  const list = useGlide<HTMLUListElement>();
  const [environment, setEnvironment] = useState("");
  const query = useQuery({ queryKey, queryFn: () => runs.secrets(path), enabled: isAdmin });
  const environments = useQuery({ queryKey: ["environments", path], queryFn: () => runs.environments(path) });
  const save = useMutation({
    mutationFn: (body: { name: string; value: string; environment: string | null }) => runs.setSecret(path, body),
    onSuccess: (_none, { name }) => {
      toast.success(`${name} saved`);
      client.invalidateQueries({ queryKey });
    },
  });
  const remove = useMutation({
    mutationFn: (secret: Secret) => runs.deleteSecret(path, secret),
    onMutate: (secret) => changeNow<Secret[]>(client, queryKey, (all) => all.filter((s) => s.name !== secret.name || s.environment !== secret.environment)),
    onError: (error, _secret, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  useTitle("Secrets", project.name);
  if (!isAdmin) return <p>Only admins can manage secrets.</p>;
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    const form = new FormData(element);
    save.mutate({ name: String(form.get("name")).trim(), value: String(form.get("value")), environment: environment || null }, { onSuccess: () => element.reset() });
  }
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_22rem]">
      <div className="space-y-3">
        <p className="text-muted-foreground">Passwords and keys for jobs, which ask for them by name with <code>secrets:</code>. Once saved, a value can be replaced but not read again. Anyone who can push can write a job that uses a secret, unless it is kept for an environment with approval.</p>
        {query.isPending && <ListSkeletons />}
        {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
        {query.data?.length === 0 && <Empty>No secrets yet.</Empty>}
        {query.data && (
          <ul ref={list} className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
            {query.data.map((secret) => (
              <li key={`${secret.environment}/${secret.name}`} className="flex items-center gap-3 bg-card px-3 py-2">
                <KeyRoundIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="grid min-w-0 flex-1"><code className="truncate font-medium">{secret.name}</code><span className="text-xs text-muted-foreground">Set {formatAgo(secret.updated_at)} by {secret.updated_by}</span></span>
                {secret.environment && <Badge variant="outline" className="font-normal">only {secret.environment}</Badge>}
                <ConfirmButton label="Delete" title={`Delete ${secret.name}?`} action="Delete secret" description="Jobs that ask for it will fail. This can't be undone." onConfirm={() => remove.mutate(secret)} />
              </li>
            ))}
          </ul>
        )}
      </div>
      <form className="grid gap-4 rounded-lg border bg-card p-4 shadow-xs" onSubmit={onSubmit}>
        <h2 className="font-medium">Add or replace a secret</h2>
        <Field label="Name"><Input name="name" required maxLength={100} pattern="[A-Za-z_][A-Za-z0-9_]*" title="Letters, digits and underscores" placeholder="DEPLOY_KEY" className="font-mono text-xs" autoComplete="off" spellCheck={false} /></Field>
        <Field label="Value"><Textarea name="value" required rows={3} maxLength={32768} className="font-mono text-xs" autoComplete="off" spellCheck={false} /></Field>
        <Field label="Who gets it"><SearchSelect label="Who gets it" value={environment} onChange={setEnvironment} options={[{ value: "", label: "All jobs that ask for it" }, ...(environments.data ?? []).map((e) => ({ value: e.name, label: `Only jobs for ${e.name}` }))]} /></Field>
        {save.isError && <ErrorText>{save.error.message}</ErrorText>}
        <Button type="submit" className="justify-self-end" pending={save.isPending}>Save secret</Button>
      </form>
    </div>
  );
}
