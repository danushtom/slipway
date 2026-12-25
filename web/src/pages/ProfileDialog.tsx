import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import type { FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import type { Me, User } from "../api";
import { OwnData } from "../OwnData";
import { changeNow } from "../pending";
import { preparePhoto } from "../photo";
import { ErrorText, Field, Modal, Person } from "../ui";
import { useServerSettings } from "./SignIn";

export function ProfileDialog({ me: shown, onClose }: { me: User; onClose: () => void }) {
  const client = useQueryClient();
  const picker = useRef<HTMLInputElement>(null);
  const settings = useServerSettings().data;
  const me: Me = { verified: true, mail_me: false, has_password: true, agreed: null, ...shown, ...client.getQueryData<Me>(["me"]) };
  const saved = (user: Me) => {
    client.setQueryData(["me"], user);
    for (const name of ["project", "org"]) client.invalidateQueries({ queryKey: [name] });
  };
  const change = (fields: Partial<Me>) => changeNow<Me>(client, ["me"], (old) => ({ ...old, ...fields }));
  const upload = useMutation({
    mutationFn: api.uploadPhoto,
    onMutate: async (photo: Blob) => {
      const preview = URL.createObjectURL(photo);
      return { undo: await change({ photo: preview }), preview };
    },
    onSuccess: saved,
    onError: (_error, _photo, context) => context?.undo(),
    onSettled: (_user, _error, _photo, context) => context && URL.revokeObjectURL(context.preview),
  });
  const prepare = useMutation({ mutationFn: preparePhoto, onSuccess: (photo) => upload.mutate(photo) });
  const remove = useMutation({
    mutationFn: api.removePhoto,
    onMutate: () => change({ photo: null }),
    onSuccess: saved,
    onError: (_error, _none, undo) => undo?.(),
  });
  const rename = useMutation({
    mutationFn: (name: string) => api.updateMe({ name }),
    onMutate: (name) => change({ name }),
    onSuccess: (user) => { saved(user); toast.success("Name saved"); },
    onError: (_error, _name, undo) => undo?.(),
  });
  const mailMe = useMutation({
    mutationFn: (mail_me: boolean) => api.updateMe({ mail_me }),
    onMutate: (mail_me) => change({ mail_me }),
    onSuccess: saved,
    onError: (error, _on, undo) => { toast.error(error.message); undo?.(); },
  });
  const password = useMutation({ mutationFn: api.changePassword });
  const photoError = prepare.error ?? upload.error ?? remove.error;

  function onRename(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    rename.mutate(String(new FormData(event.currentTarget).get("name")));
  }

  function onPassword(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    const form = new FormData(element);
    const everything = form.get("everything") !== null;
    password.mutate(
      { current: String(form.get("current")), new: String(form.get("new")), everything },
      {
        onSuccess: () => {
          element.reset();
          if (everything) for (const name of ["tokens", "connections"]) client.invalidateQueries({ queryKey: [name] });
          toast.success(`Password changed. Other devices ${everything ? "and apps " : ""}are signed out.`);
        },
      },
    );
  }

  return (
    <Modal title="Your profile" onClose={onClose}>
      <section className="flex flex-wrap items-center gap-4">
        <Person person={me} size="xl" />
        <div className="grid gap-2">
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" pending={prepare.isPending || upload.isPending} onClick={() => picker.current?.click()}>
              {me.photo ? "Change photo" : "Upload photo"}
            </Button>
            {me.photo && <Button variant="ghost" disabled={remove.isPending} onClick={() => remove.mutate()}>Remove photo</Button>}
          </div>
          <p className="text-muted-foreground">Shown to people in your projects. The middle of the picture is used.</p>
          {photoError && <ErrorText>{photoError.message}</ErrorText>}
        </div>
        <input
          ref={picker} type="file" accept="image/*" className="hidden" aria-label="Photo file"
          onChange={(e) => {
            const file = e.target.files?.[0];
            e.target.value = "";
            if (file) prepare.mutate(file);
          }}
        />
      </section>

      <form onSubmit={onRename} className="grid gap-3 border-t pt-4">
        <div className="flex items-end gap-2">
          <Field label="Name" className="flex-1"><Input name="name" defaultValue={me.name} required maxLength={80} autoComplete="name" /></Field>
          <Button type="submit" variant="outline" pending={rename.isPending}>Save name</Button>
        </div>
        {rename.isError && <ErrorText>{rename.error.message}</ErrorText>}
      </form>

      {settings?.mail && (
        <label className="flex items-start gap-2 border-t pt-4">
          <input type="checkbox" className="mt-0.5 size-4 accent-primary" checked={me.mail_me} onChange={(e) => mailMe.mutate(e.target.checked)} />
          <span>Email me about what I have not seen <span className="block text-muted-foreground">Only after a few minutes, and never the same thing twice.{!me.verified && " Confirm your address first."}</span></span>
        </label>
      )}

      {me.has_password && settings?.passwords !== false && <form onSubmit={onPassword} className="grid gap-3 border-t pt-4">
        {/* Lets password managers know which account this is for. */}
        <input type="email" name="email" value={me.email} readOnly hidden autoComplete="username" />
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Current password"><Input name="current" type="password" required autoComplete="current-password" /></Field>
          <Field label="New password (at least 10 characters)"><Input name="new" type="password" required minLength={10} maxLength={256} autoComplete="new-password" /></Field>
        </div>
        <label className="flex items-start gap-2">
          <input type="checkbox" name="everything" className="mt-0.5 size-4 accent-primary" />
          <span>Also end my access tokens and AI apps <span className="block text-muted-foreground">For when someone else may have been in your account.</span></span>
        </label>
        {password.isError && <ErrorText>{password.error.message}</ErrorText>}
        <Button type="submit" variant="outline" className="justify-self-end" pending={password.isPending}>Change password</Button>
      </form>}

      <section className="grid gap-2 border-t pt-4">
        <h3 className="font-medium">Your data</h3>
        <OwnData me={me} />
      </section>
    </Modal>
  );
}
