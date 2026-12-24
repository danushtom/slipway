import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import type { User } from "../api";
import { useTitle } from "../hooks";
import { suggestSlug } from "../names";
import { ErrorText, Field } from "../ui";
import { TopBar } from "./TopBar";

export function NewOrg({ me, first = false }: { me: User; first?: boolean }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [typedSlug, setTypedSlug] = useState<string | null>(null);
  const slug = typedSlug ?? suggestSlug(name);
  const create = useMutation({
    mutationFn: api.createOrg,
    onSuccess: async (org) => {
      client.setQueryData(["org", org.slug], org);
      await client.invalidateQueries({ queryKey: ["orgs"] });
      navigate(`/o/${org.slug}`);
    },
  });
  useTitle("New organisation");

  return (
    <>
      <TopBar me={me} />
      <main id="main" tabIndex={-1} className="mx-auto max-w-md animate-in px-4 py-12 text-sm duration-200 outline-none fade-in-0 slide-in-from-bottom-1">
        <h1 className="text-xl font-semibold">{first ? `Welcome, ${me.name}` : "New organisation"}</h1>
        <p className="mt-1 mb-6 text-muted-foreground">
          An organisation holds your projects and the people who work on them. Nothing is shared between organisations.
          {first && " Joining a team that already has one? Ask them for an invitation link instead."}
        </p>
        <form className="grid gap-4" onSubmit={(e: FormEvent) => { e.preventDefault(); create.mutate({ name, slug }); }}>
          <Field label="Name"><Input value={name} onChange={(e) => setName(e.target.value)} required maxLength={80} autoComplete="organization" /></Field>
          <Field label="Web address">
            <Input value={slug} onChange={(e) => setTypedSlug(e.target.value.toLowerCase())} required minLength={2} maxLength={40} pattern="[a-z0-9][a-z0-9\-]*[a-z0-9]" title="Lowercase letters, digits and hyphens" />
            <span className="break-all text-muted-foreground">{window.location.host}/o/{slug || "…"} (it can't be changed later)</span>
          </Field>
          {create.isError && <ErrorText>{create.error.message}</ErrorText>}
          <Button type="submit" size="lg" pending={create.isPending}>Create organisation</Button>
        </form>
      </main>
    </>
  );
}
