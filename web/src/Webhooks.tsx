import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleCheckIcon, CircleXIcon, ClockIcon, WebhookIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { toast } from "sonner";
import { Badge } from "./components/ui/badge";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { CopyField } from "./CopyField";
import { useProject } from "./data";
import { formatAgo, formatMoment } from "./dates";
import { ListSkeletons } from "./loading";
import { MultiSelect } from "./MultiSelect";
import { orgApi } from "./orgApi";
import type { Delivery, Hook, HookInput } from "./orgApi";
import { ConfirmButton, ErrorText, Field, Modal, useCloseModal } from "./ui";

const EVENTS = [
  { value: "item", label: "Work items" }, { value: "comment", label: "Comments" }, { value: "sprint", label: "Sprints" }, { value: "code", label: "Code and pull requests" },
  { value: "run", label: "Pipelines" }, { value: "page", label: "Docs" }, { value: "test", label: "Tests" }, { value: "package", label: "Packages" },
];

const LOOKS = {
  sent: { icon: CircleCheckIcon, color: "text-emerald-600", label: "Arrived" },
  waiting: { icon: ClockIcon, color: "text-amber-600", label: "Will be tried again" },
  failed: { icon: CircleXIcon, color: "text-red-600", label: "Given up" },
};

/** Addresses of other programs that are told about changes in the project. */
export function Webhooks() {
  const { path } = useProject();
  const client = useQueryClient();
  const queryKey = ["hooks", path];
  const [editing, setEditing] = useState<Hook | "new" | null>(null);
  const [secret, setSecret] = useState<string | null>(null);
  const query = useQuery({ queryKey, queryFn: () => orgApi.hooks(path), refetchInterval: 10_000 });
  const refresh = () => client.invalidateQueries({ queryKey });
  const failed = (error: Error) => toast.error(error.message);
  const remove = useMutation({ mutationFn: (id: string) => orgApi.deleteHook(path, id), onSuccess: refresh, onError: failed });
  const ping = useMutation({ mutationFn: (id: string) => orgApi.pingHook(path, id), onSuccess: () => { toast.success("On its way"); setTimeout(refresh, 1500); }, onError: failed });
  const again = useMutation({ mutationFn: ({ id, delivery }: { id: string; delivery: Delivery }) => orgApi.sendAgain(path, id, delivery.id), onSuccess: () => { setTimeout(refresh, 1500); }, onError: failed });
  return (
    <section className="mt-10 border-t pt-6">
      <h2 className="text-base font-medium">Webhooks</h2>
      <p className="mb-4 max-w-3xl text-muted-foreground">Tells other programs when something changes, by calling an address of theirs. The call says what changed; they get the rest from the API with an access token.</p>
      {query.isPending && <ListSkeletons count={1} />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      <ul className="mb-4 space-y-3 empty:hidden">
        {query.data?.map((hook) => (
          <li key={hook.id} className="rounded-lg border bg-card shadow-xs">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5">
              <WebhookIcon className="size-4 text-muted-foreground" aria-hidden="true" />
              <span className="min-w-48 flex-1 font-medium break-all">{hook.url} {!hook.active && <Badge variant="secondary">Off</Badge>}</span>
              <span className="text-xs text-muted-foreground">{EVENTS.filter((e) => hook.events.includes(e.value)).map((e) => e.label).join(", ")}</span>
              <span className="flex">
                <Button variant="ghost" size="sm" disabled={ping.isPending} onClick={() => ping.mutate(hook.id)}>Try it</Button>
                <Button variant="ghost" size="sm" onClick={() => setEditing(hook)}>Change</Button>
                <ConfirmButton label="Delete" title="Delete this webhook?" action="Delete webhook" description={`${hook.url} is no longer told about changes.`} onConfirm={() => remove.mutate(hook.id)} />
              </span>
            </div>
            {hook.deliveries.length > 0 && (
              <details className="border-t px-3 py-2">
                <summary className="cursor-pointer text-xs text-muted-foreground">Last calls</summary>
                <ul className="mt-2 space-y-1">
                  {hook.deliveries.map((d) => {
                    const { icon: Icon, color, label } = LOOKS[d.status];
                    return (
                      <li key={d.id} className="flex items-center gap-2 text-xs">
                        <Icon role="img" aria-label={label} className={`size-3.5 shrink-0 ${color}`} /><span className="w-16">{d.event}</span>
                        <span className="min-w-0 flex-1 truncate text-muted-foreground" title={d.answer ?? undefined}>{d.answer ?? label}{d.tries > 1 && `, ${d.tries} tries`}</span>
                        <time dateTime={d.at} title={formatMoment(d.at)} className="text-muted-foreground">{formatAgo(d.at)}</time>
                        <Button variant="ghost" size="xs" onClick={() => again.mutate({ id: hook.id, delivery: d })}>Send again</Button>
                      </li>
                    );
                  })}
                </ul>
              </details>
            )}
          </li>
        ))}
      </ul>
      {secret && (
        <div role="status" className="mb-4 grid max-w-3xl animate-in gap-2 rounded-lg border border-primary/30 bg-primary/5 p-3 fade-in-0">
          <p>This secret signs every call. Copy it now: it is not shown again.</p>
          <CopyField label="webhook secret" value={secret} />
          <p className="text-muted-foreground">The header <code>x-slipway-signature</code> holds the SHA-256 HMAC of the body, made with this secret.</p>
        </div>
      )}
      <Button variant="outline" onClick={() => { setSecret(null); setEditing("new"); }}>Add webhook</Button>
      {editing && <Modal title={editing === "new" ? "Add webhook" : "Change webhook"} onClose={() => setEditing(null)}><HookForm old={editing === "new" ? null : editing} onSaved={(made) => { setSecret(made); refresh(); }} /></Modal>}
    </section>
  );
}

function HookForm({ old, onSaved }: { old: Hook | null; onSaved: (secret: string | null) => void }) {
  const { path } = useProject();
  const close = useCloseModal();
  const [events, setEvents] = useState(old?.events ?? ["item"]);
  const save = useMutation({
    mutationFn: async (body: HookInput) => {
      if (!old) return (await orgApi.createHook(path, body)).secret;
      await orgApi.updateHook(path, old.id, body);
      return null;
    },
    onSuccess: (secret) => { onSaved(secret); close(); },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    save.mutate({ url: String(form.get("url")).trim(), events, active: form.has("active") });
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Address to call"><Input name="url" type="url" required maxLength={1000} defaultValue={old?.url} placeholder="https://example.com/slipway" /></Field>
      <Field label="Tell it about"><MultiSelect label="Events" empty="Choose something" values={events} onChange={setEvents} options={EVENTS} /></Field>
      <label className="flex items-center gap-2 text-sm"><input type="checkbox" name="active" defaultChecked={old?.active ?? true} className="size-4 accent-primary" /> Switched on</label>
      {save.isError && <ErrorText>{save.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" disabled={events.length === 0} pending={save.isPending}>Save webhook</Button>
    </form>
  );
}
