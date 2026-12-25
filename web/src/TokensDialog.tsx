import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { KeyRoundIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { toast } from "sonner";
import { api } from "./api";
import type { AccessToken } from "./api";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { NativeSelect } from "./components/ui/native-select";
import { CopyField } from "./CopyField";
import { formatAgo, formatMoment } from "./dates";
import { useGlide } from "./hooks";
import { LineSkeletons } from "./loading";
import { changeNow } from "./pending";
import { ConfirmButton, ErrorText, Field, Modal } from "./ui";

/** A person's access tokens: passwords for Git and for programs. */
export function TokensDialog({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const queryKey = ["tokens"];
  const list = useGlide<HTMLUListElement>();
  const [made, setMade] = useState<{ name: string; token: string } | null>(null);
  const tokens = useQuery({ queryKey, queryFn: api.tokens });
  const create = useMutation({
    mutationFn: api.createToken,
    onSuccess: ({ token, ...about }) => {
      setMade({ name: about.name, token });
      client.setQueryData<AccessToken[]>(queryKey, (all) => [about, ...(all ?? [])]);
    },
  });
  const remove = useMutation({
    mutationFn: api.deleteToken,
    onMutate: (id) => {
      setMade(null);
      return changeNow<AccessToken[]>(client, queryKey, (all) => all.filter((t) => t.id !== id));
    },
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    const form = new FormData(element);
    setMade(null);
    create.mutate(
      { name: String(form.get("name")), can_write: form.get("access") === "write", days: Number(form.get("days")) || null },
      { onSuccess: () => element.reset() },
    );
  }

  return (
    <Modal title="Access tokens" onClose={onClose}>
      <p className="text-muted-foreground">Git and other programs use these instead of your password. A token can do what you can do, except change your account.</p>
      <form className="grid gap-3 sm:grid-cols-[1fr_auto_auto_auto] sm:items-end" onSubmit={onSubmit}>
        <Field label="What is it for?"><Input name="name" required maxLength={80} placeholder="Git on my laptop" autoComplete="off" /></Field>
        <Field label="Access"><NativeSelect name="access" defaultValue="write"><option value="write">Read and write</option><option value="read">Read only</option></NativeSelect></Field>
        <Field label="Works for"><NativeSelect name="days" defaultValue="90"><option value="30">30 days</option><option value="90">90 days</option><option value="365">A year</option><option value="">No limit</option></NativeSelect></Field>
        <Button type="submit" pending={create.isPending}>Create</Button>
      </form>
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      {made && (
        <div role="status" className="grid animate-in gap-2 rounded-lg border border-primary/30 bg-primary/5 p-3 duration-200 fade-in-0 zoom-in-98">
          <p><span className="font-medium">{made.name}</span> is ready. Copy it now: it is not shown again.</p>
          <CopyField label="access token" value={made.token} />
        </div>
      )}
      {tokens.isPending && <LineSkeletons />}
      {tokens.isError && !tokens.data && <ErrorText>{tokens.error.message}</ErrorText>}
      {tokens.data && (
        <ul ref={list} className="divide-y rounded-lg border empty:hidden">
          {tokens.data.map((t) => (
            <li key={t.id} className="flex items-center gap-3 bg-card px-3 py-2 first:rounded-t-lg last:rounded-b-lg">
              <KeyRoundIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
              <span className="grid min-w-0 flex-1">
                <span className="truncate font-medium">{t.name}</span>
                <span className="text-xs text-muted-foreground">
                  {t.can_write ? "Read and write" : "Read only"}, {t.last_used_at ? `last used ${formatAgo(t.last_used_at)}` : "not used yet"}{t.expires_at && <>, until <time dateTime={t.expires_at}>{formatMoment(t.expires_at)}</time></>}
                </span>
              </span>
              <ConfirmButton label="Delete" title={`Delete ${t.name}?`} action="Delete token" description="Programs that use it lose access at once. This can't be undone." onConfirm={() => remove.mutate(t.id)} />
            </li>
          ))}
        </ul>
      )}
    </Modal>
  );
}
