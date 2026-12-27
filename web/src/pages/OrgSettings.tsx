import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { FormEvent } from "react";
import { useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import type { Org } from "../api";
import { useTitle } from "../hooks";
import { changeNow } from "../pending";
import { BuildMachines, Runners } from "../Runners";
import { ConfirmButton, Field, PageHead } from "../ui";
import { useOrg } from "./OrgShell";

export function OrgSettings() {
  const { org, isAdmin, isOwner } = useOrg();
  const client = useQueryClient();
  const navigate = useNavigate();
  const rename = useMutation({
    mutationFn: (name: string) => api.renameOrg(org.slug, name),
    onMutate: (name) => changeNow<Org>(client, ["org", org.slug], (old) => ({ ...old, name })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["orgs"] });
      toast.success("Name saved");
    },
    onError: (error, _name, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  const remove = useMutation({
    mutationFn: () => api.deleteOrg(org.slug),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ["orgs"] });
      navigate("/", { replace: true });
      toast.success(`${org.name} deleted`);
    },
    onError: (error) => toast.error(error.message),
  });
  useTitle("Settings", org.name);

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    rename.mutate(String(new FormData(event.currentTarget).get("name")));
  }

  if (!isAdmin) return <p>Only owners and admins can change these settings.</p>;
  return (
    <>
      <PageHead title="Settings" />
      <form onSubmit={onSubmit} className="flex max-w-md items-end gap-2">
        <Field label="Organisation name" className="flex-1"><Input name="name" defaultValue={org.name} required maxLength={80} /></Field>
        <Button type="submit" variant="outline">Save name</Button>
      </form>
      <p className="mt-3 text-muted-foreground">Web address: {window.location.host}/o/{org.slug}</p>
      <div className="mt-10"><BuildMachines org={org} /><Runners org={org.slug} /></div>
      {isOwner && (
        <section className="mt-10 grid justify-items-start gap-2 border-t pt-6">
          <h2 className="text-base font-medium">Delete organisation</h2>
          <p className="text-muted-foreground">
            {org.project_count > 0
              ? `Delete its ${org.project_count === 1 ? "project" : `${org.project_count} projects`} first, each from its own settings.`
              : "Everyone loses access and the web address becomes free for others. This can't be undone."}
          </p>
          {org.project_count === 0 && (
            <ConfirmButton
              label="Delete organisation" title={`Delete ${org.name}?`} action="Delete organisation" typeToConfirm={org.slug}
              description="This can't be undone." busy={remove.isPending} onConfirm={() => remove.mutate()}
            />
          )}
        </section>
      )}
    </>
  );
}
