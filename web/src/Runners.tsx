import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ServerIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { toast } from "sonner";
import { Badge } from "./components/ui/badge";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { api } from "./api";
import type { Org } from "./api";
import { CopyField } from "./CopyField";
import { formatAgo } from "./dates";
import { useGlide } from "./hooks";
import { cn } from "./lib/utils";
import { ListSkeletons } from "./loading";
import { changeNow } from "./pending";
import { runs } from "./runs";
import type { Runner } from "./runs";
import { ConfirmButton, ErrorText, Field } from "./ui";

/** A runner asks for work at least every 20 seconds. */
const isOnline = (runner: Runner) => runner.seen_at !== null && Date.now() - Date.parse(runner.seen_at) < 60_000;

/** Whether pipelines may use the machines of whoever runs this server. */
export function BuildMachines({ org }: { org: Org }) {
  const client = useQueryClient();
  const queryKey = ["org", org.slug];
  const change = useMutation({
    mutationFn: (enabled: boolean) => api.useBuildMachines(org.slug, enabled),
    onMutate: (enabled) => changeNow<Org>(client, queryKey, (old) => ({ ...old, build_machines: old.build_machines && { ...old.build_machines, enabled } })),
    onSuccess: (updated) => client.setQueryData(queryKey, updated),
    onError: (error, _enabled, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  if (!org.build_machines) return null;
  const { enabled, used_minutes } = org.build_machines;
  const minutes = org.plans.find((p) => p.id === org.plan)?.build_minutes ?? 0;
  return (
    <section className="mb-10 border-t pt-6">
      <h2 className="text-base font-medium">Our build machines</h2>
      <p className="mb-3 max-w-3xl text-muted-foreground">Pipelines run on our machines, each job sealed off from all others and deleted afterwards. If a runner of your own is connected and suits, it goes first.</p>
      <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-0.5 size-4 accent-primary" checked={enabled} onChange={(e) => change.mutate(e.target.checked)} />
        <span>Use them<span className="block text-xs text-muted-foreground">{enabled ? `${used_minutes.toLocaleString()} of ${minutes.toLocaleString()} minutes used this month` : "Your code only goes to runners of your own"}</span></span>
      </label>
    </section>
  );
}

export function Runners({ org }: { org: string }) {
  const client = useQueryClient();
  const queryKey = ["runners", org];
  const list = useGlide<HTMLUListElement>();
  const [made, setMade] = useState<{ name: string; token: string } | null>(null);
  const query = useQuery({ queryKey, queryFn: () => runs.runners(org), refetchInterval: 15_000 });
  const add = useMutation({
    mutationFn: (name: string) => runs.addRunner(org, name),
    onSuccess: ({ token, ...runner }) => {
      setMade({ name: runner.name, token });
      client.setQueryData<Runner[]>(queryKey, (all) => [...(all ?? []), runner]);
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => runs.deleteRunner(org, id),
    onMutate: (id) => changeNow<Runner[]>(client, queryKey, (all) => all.filter((r) => r.id !== id)),
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    setMade(null);
    add.mutate(String(new FormData(element).get("name")), { onSuccess: () => element.reset() });
  }
  return (
    <section className="border-t pt-6">
      <h2 className="text-base font-medium">Your own runners</h2>
      <p className="mb-4 max-w-3xl text-muted-foreground">Programs that carry out pipeline jobs, on your own computers. They run what is in your repositories, so give them a machine of their own.</p>
      {query.isPending && <ListSkeletons count={2} />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && (
        <ul ref={list} className="mb-4 divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
          {query.data.map((runner) => (
            <li key={runner.id} className="flex items-center gap-3 bg-card px-3 py-2.5">
              <span className="relative"><ServerIcon className="size-5 text-muted-foreground" aria-hidden="true" /><span className={cn("absolute -right-0.5 -bottom-0.5 size-2.5 rounded-full ring-2 ring-background transition-colors", isOnline(runner) ? "bg-emerald-500" : "bg-neutral-300")} /></span>
              <span className="grid min-w-0 flex-1"><span className="truncate font-medium">{runner.name}</span><span className="text-xs text-muted-foreground">{isOnline(runner) ? "Connected" : runner.seen_at ? `Last seen ${formatAgo(runner.seen_at)}` : "Never connected"}{runner.version && `, version ${runner.version}`}</span></span>
              {runner.labels.map((label) => <Badge key={label} variant="secondary">{label}</Badge>)}
              <ConfirmButton label="Remove" title={`Remove ${runner.name}?`} action="Remove runner" description="Its token stops working. A job it is doing now will fail." onConfirm={() => remove.mutate(runner.id)} />
            </li>
          ))}
        </ul>
      )}
      {made && (
        <div role="status" className="mb-4 grid max-w-3xl animate-in gap-2 rounded-lg border border-primary/30 bg-primary/5 p-3 fade-in-0">
          <p>Start <span className="font-medium">{made.name}</span> with this token. Copy it now: it is not shown again.</p>
          <CopyField label="runner token" value={made.token} />
          <p className="text-muted-foreground">Set it as SLIPWAY_RUNNER_TOKEN, and SLIPWAY_URL to {window.location.origin}. docs/PIPELINES.md says how to run it.</p>
        </div>
      )}
      <form className="flex max-w-md items-end gap-2" onSubmit={onSubmit}>
        <Field label="New runner" className="flex-1"><Input name="name" required maxLength={60} placeholder="Build server" autoComplete="off" /></Field>
        <Button type="submit" variant="outline" pending={add.isPending}>Add runner</Button>
      </form>
      {add.isError && <ErrorText>{add.error.message}</ErrorText>}
    </section>
  );
}
