import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { api, splitPath } from "../api";
import type { Member, OrgMember, Project, Role, User } from "../api";
import { refreshLists, useProject } from "../data";
import { useGlide, useReveal, useTitle } from "../hooks";
import { LoadMore } from "../loading";
import { changeNow } from "../pending";
import { SearchSelect, memberOptions } from "../SearchSelect";
import { ConfirmButton, Empty, ErrorText, Field, PageHead, Person } from "../ui";
import { ProfileDialog } from "./ProfileDialog";

const ROLES: { id: Role; label: string }[] = [
  { id: "viewer", label: "Viewer: can read" },
  { id: "member", label: "Member: can read and edit" },
  { id: "admin", label: "Admin: can also manage people" },
];

export function People({ me }: { me: User }) {
  const { project, path } = useProject();
  const org = useQuery({ queryKey: ["org", splitPath(path).org], queryFn: () => api.org(splitPath(path).org) });
  const client = useQueryClient();
  const isAdmin = project.role === "admin";
  const [editing, setEditing] = useState(false);
  const [choice, setChoice] = useState("");
  const [search, setSearch] = useState("");
  const text = search.trim().toLowerCase();
  const { shown, query } = useReveal(project.members.filter((m) => `${m.name} ${m.email} ${m.position}`.toLowerCase().includes(text)));
  useTitle("People", project.name);
  const list = useGlide<HTMLUListElement>();
  const queryKey = ["project", path];
  const changeMembers = (change: (members: Member[]) => Member[]) =>
    changeNow<Project>(client, queryKey, (old) => ({ ...old, members: change(old.members) }));
  const saved = (updated: Project) => {
    client.setQueryData(queryKey, updated);
    refreshLists(client, path);
  };
  const failed = (error: Error, _change: unknown, undo?: () => void) => {
    toast.error(error.message);
    undo?.();
    client.invalidateQueries({ queryKey });
  };
  const add = useMutation({
    mutationFn: ({ person, role }: { person: OrgMember; role: Role }) => api.addMember(path, { user_id: person.id, role }),
    onMutate: ({ person, role }) => changeMembers((all) => [...all, { ...person, role }]),
    onSuccess: saved,
    onError: failed,
  });
  const change = useMutation({
    mutationFn: ({ id, role }: { id: string; role: Role }) => api.changeRole(path, id, role),
    onMutate: ({ id, role }) => changeMembers((all) => all.map((m) => (m.id === id ? { ...m, role } : m))),
    onSuccess: saved,
    onError: failed,
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.removeMember(path, id),
    onMutate: (id) => changeMembers((all) => all.filter((m) => m.id !== id)),
    onSuccess: saved,
    onError: failed,
  });

  const candidates = org.data?.members.filter((p) => !project.members.some((m) => m.id === p.id)) ?? [];
  const chosen = candidates.find((p) => p.id === choice);

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!chosen) return;
    setChoice("");
    add.mutate({ person: chosen, role: new FormData(event.currentTarget).get("role") as Role });
  }

  return (
    <div className="w-full text-sm">
      <PageHead title="People" />
      <Input type="search" className="mb-4 sm:max-w-xs" aria-label="Search people" placeholder="Search name, email or position" value={search} onChange={(e) => setSearch(e.target.value)} />
      {shown.length === 0 && <Empty>Nobody matches “{search.trim()}”.</Empty>}
      <ul ref={list} className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {shown.map((m) => (
          <li key={m.id} className="flex flex-wrap items-center gap-3 bg-card px-4 py-3 transition-colors hover:bg-muted/40">
            <Person person={m} size="lg" />
            <span className="grid min-w-48 flex-1 break-words">
              <span className="flex flex-wrap items-center gap-2"><span className="font-medium">{m.name}{m.id === me.id && " (you)"}</span>{m.position && <Badge variant="secondary">{m.position}</Badge>}</span>
              <span className="text-muted-foreground">{m.email}</span>
            </span>
            <NativeSelect aria-label={`Role for ${m.name}`} value={m.role} disabled={!isAdmin} onChange={(e) => change.mutate({ id: m.id, role: e.target.value as Role })}>
              {ROLES.map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
            </NativeSelect>
            {m.id === me.id && <Button variant="ghost" size="sm" onClick={() => setEditing(true)}>Edit profile</Button>}
            {isAdmin && m.id !== me.id && (
              <ConfirmButton
                label="Remove" title={`Remove ${m.name} from this project?`} action="Remove"
                description="Items assigned to them become unassigned. They lose access, unless they are an owner or admin of the organisation."
                onConfirm={() => remove.mutate(m.id)}
              />
            )}
          </li>
        ))}
      </ul>
      <LoadMore query={query} skeleton={null} />
      {editing && <ProfileDialog me={me} onClose={() => setEditing(false)} />}
      {isAdmin && (
        <form onSubmit={onSubmit} className="mt-8 grid max-w-3xl gap-4">
          <div>
            <h2 className="text-base font-medium">Add someone</h2>
            <p className="text-muted-foreground">
              {org.data && candidates.length === 0 ? "Everyone in the organisation is already here." : "Choose from the people in your organisation."}{" "}
              <Link to={`/o/${splitPath(path).org}/members`} className="text-primary underline">Invite someone new</Link>
            </p>
          </div>
          <div className="grid items-end gap-4 sm:grid-cols-[1fr_16rem_auto]">
            <Field label="Person">
              <SearchSelect
                label="Person" growing value={choice} onChange={setChoice} disabled={candidates.length === 0}
                selected={{ value: "", label: "Choose someone" }} options={memberOptions(candidates)}
              />
            </Field>
            <Field label="Role">
              <NativeSelect className="w-full" name="role" defaultValue="member">{ROLES.map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}</NativeSelect>
            </Field>
            <Button type="submit" disabled={!chosen}>Add to project</Button>
          </div>
          {org.isError && <ErrorText>{org.error.message}</ErrorText>}
        </form>
      )}
    </div>
  );
}
