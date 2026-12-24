import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { api } from "../api";
import { useReveal, useTitle } from "../hooks";
import { ListSkeletons, LoadMore } from "../loading";
import { suggestKey } from "../names";
import { Empty, ErrorText, Field, Modal, PageHead, ProjectKey } from "../ui";
import { useOrg } from "./OrgShell";

function NewProject({ slug, onClose }: { slug: string; onClose: () => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const [typedKey, setTypedKey] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: (body: { key: string; name: string; description: string }) => api.createProject(slug, body),
    onSuccess: (project) => {
      client.invalidateQueries({ queryKey: ["projects", slug] });
      client.invalidateQueries({ queryKey: ["org", slug] });
      navigate(`/o/${slug}/p/${project.key}/board`);
    },
  });
  const key = typedKey ?? suggestKey(name);

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const description = String(new FormData(event.currentTarget).get("description") ?? "");
    create.mutate({ name, key, description });
  }

  return (
    <Modal title="New project" onClose={onClose}>
      <form onSubmit={onSubmit} className="grid gap-4">
        <Field label="Name"><Input value={name} onChange={(e) => setName(e.target.value)} required maxLength={80} /></Field>
        <Field label="Key">
          <Input value={key} onChange={(e) => setTypedKey(e.target.value.toUpperCase())} required minLength={2} maxLength={10} pattern="[A-Z][A-Z0-9]+" title="2 to 10 letters or digits, starting with a letter" />
          <span className="text-muted-foreground">Used in item numbers, such as WEB-12. It can't be changed later.</span>
        </Field>
        <Field label="Description (optional)"><Textarea name="description" rows={3} maxLength={500} /></Field>
        {create.isError && <ErrorText>{create.error.message}</ErrorText>}
        <Button type="submit" className="justify-self-end" pending={create.isPending}>Create project</Button>
      </form>
    </Modal>
  );
}

export function Projects() {
  const { org, isAdmin } = useOrg();
  const [adding, setAdding] = useState(false);
  const projects = useQuery({ queryKey: ["projects", org.slug], queryFn: () => api.projects(org.slug) });
  const [search, setSearch] = useState("");
  const text = search.trim().toLowerCase();
  const found = projects.data?.filter((p) => `${p.key} ${p.name} ${p.description}`.toLowerCase().includes(text)) ?? [];
  const { shown, query } = useReveal(found);
  const limit = org.plans.find((p) => p.id === org.plan)?.projects ?? null;
  const full = limit !== null && org.project_count >= limit;
  useTitle("Projects", org.name);

  return (
    <>
      <PageHead title="Projects">
        {isAdmin && (full
          ? <p className="text-muted-foreground">Your plan has room for {limit} projects. <Link to="plan" className="text-primary underline">See plans</Link></p>
          : <Button onClick={() => setAdding(true)}>New project</Button>)}
      </PageHead>
      {projects.isPending && <ListSkeletons />}
      {projects.isError && <ErrorText>{projects.error.message}</ErrorText>}
      {projects.data?.length === 0 && (
        <Empty>{isAdmin ? "No projects yet. Create the first one to start planning." : "You haven't been added to a project yet. Ask an admin of this organisation."}</Empty>
      )}
      {!!projects.data?.length && (
        <Input type="search" className="mb-4 sm:max-w-xs" aria-label="Search projects" placeholder="Search projects" value={search} onChange={(e) => setSearch(e.target.value)} />
      )}
      {!!projects.data?.length && found.length === 0 && <Empty>No projects match “{search.trim()}”.</Empty>}
      <ul className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {shown.map((p) => (
          <li key={p.key}>
            <Link to={`/o/${org.slug}/p/${p.key}/board`} className="flex h-full items-center gap-4 rounded-lg border bg-card px-4 py-3 text-sm shadow-xs transition duration-150 hover:-translate-y-0.5 hover:border-primary/40 hover:shadow-md active:translate-y-0 active:scale-[0.995]">
              <span className="w-20 shrink-0"><ProjectKey>{p.key}</ProjectKey></span>
              <span className="grid min-w-0 break-words">
                <span className="font-medium">{p.name}</span>
                {p.description && <span className="text-muted-foreground">{p.description}</span>}
              </span>
            </Link>
          </li>
        ))}
      </ul>
      <LoadMore query={query} skeleton={null} />
      {adding && <NewProject slug={org.slug} onClose={() => setAdding(false)} />}
    </>
  );
}
