import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import type { Me } from "./api";
import { ExportButton, download } from "./exporting";
import { LineSkeletons } from "./loading";
import { ownApi } from "./ownApi";
import { ErrorText, Field, Modal, useCloseModal } from "./ui";
import { useServerSettings } from "./pages/SignIn";

/** A copy of everything about a person, and the way out. */
export function OwnData({ me }: { me: Me }) {
  const [leaving, setLeaving] = useState(false);
  return (
    <>
      <div className="flex flex-wrap gap-2">
        <ExportButton onExport={() => download("/me/export")}>Download a copy</ExportButton>
        <Button variant="ghost" className="text-destructive hover:text-destructive" onClick={() => setLeaving(true)}>Delete account</Button>
      </div>
      {leaving && <Modal title="Delete your account?" onClose={() => setLeaving(false)}><DeleteAccount me={me} /></Modal>}
    </>
  );
}

const list = new Intl.ListFormat("en", { type: "conjunction" });

function DeleteAccount({ me }: { me: Me }) {
  const client = useQueryClient();
  const close = useCloseModal();
  const settings = useServerSettings().data;
  const leaving = useQuery({ queryKey: ["leaving"], queryFn: ownApi.leaving, staleTime: 0, gcTime: 0 });
  const remove = useMutation({
    mutationFn: ownApi.deleteAccount,
    onSuccess: () => {
      client.clear();
      window.location.assign("/");
    },
  });
  const [typed, setTyped] = useState("");
  const asksPassword = me.has_password && settings?.passwords !== false;

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    remove.mutate({ email: typed, password: String(new FormData(event.currentTarget).get("password") ?? "") });
  }

  if (leaving.isPending) return <LineSkeletons />;
  if (leaving.isError) return <ErrorText>{leaving.error.message}</ErrorText>;
  const { deleted, stuck } = leaving.data;
  if (stuck.length > 0) {
    return (
      <div className="grid gap-4 text-sm">
        <p>You are the only owner of <strong className="font-medium">{list.format(stuck)}</strong>, and others work there. Make someone else owner under Members first, or remove everyone. Then you can delete your account.</p>
        <Button variant="outline" className="justify-self-end" onClick={close}>Close</Button>
      </div>
    );
  }
  return (
    <form onSubmit={onSubmit} className="grid gap-4 text-sm">
      <ul className="grid list-disc gap-1.5 pl-5">
        <li>Your details, photo, access tokens and connected apps are deleted at once.</li>
        {deleted.length > 0 && <li className="text-destructive"><strong className="font-medium">{list.format(deleted)}</strong> {deleted.length === 1 ? "is" : "are"} deleted with everything in {deleted.length === 1 ? "it" : "them"}, as nobody else is there.</li>}
        <li>What you wrote for others stays with them, but under the name "Deleted account". Git commits keep your name.</li>
        <li>This can't be undone. Download a copy first if you want to keep something.</li>
      </ul>
      <Field label={`Type ${me.email} to confirm`}><Input value={typed} onChange={(e) => setTyped(e.target.value)} required autoComplete="off" autoCapitalize="none" spellCheck={false} /></Field>
      {asksPassword && <Field label="Your password"><Input name="password" type="password" required autoComplete="current-password" /></Field>}
      {remove.isError && <ErrorText>{remove.error.message}</ErrorText>}
      <div className="flex justify-end gap-2">
        <Button variant="outline" onClick={close}>Keep my account</Button>
        <Button type="submit" variant="destructive" disabled={typed.trim().toLowerCase() !== me.email} pending={remove.isPending || remove.isSuccess}>Delete account</Button>
      </div>
    </form>
  );
}
