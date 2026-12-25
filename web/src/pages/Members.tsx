import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CopyIcon } from "lucide-react";
import { Suspense, lazy, useState } from "react";
import type { FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { ApiError, api } from "../api";
import type { Invitation, Org, OrgMember, OrgRole } from "../api";
import { formatMoment } from "../dates";
import { ExportButton, download } from "../exporting";
import { useGlide, useReveal, useTitle } from "../hooks";
import { ListSkeletons, LoadMore } from "../loading";
import { changeNow } from "../pending";
import { PositionField, PositionInPlace } from "../PositionField";
import { ConfirmButton, Empty, ErrorText, Field, PageHead, Person } from "../ui";
import { useOrg } from "./OrgShell";
import { useServerSettings } from "./SignIn";

const PeopleImport = lazy(() => import("../imports").then((all) => ({ default: all.PeopleImport })));

const ROLES: { id: OrgRole; label: string }[] = [
  { id: "member", label: "Member: sees projects they're added to" },
  { id: "admin", label: "Admin: manages people and all projects" },
  { id: "owner", label: "Owner: also manages the plan" },
];

export function Members() {
  const { me, org, isAdmin, isOwner } = useOrg();
  const client = useQueryClient();
  const navigate = useNavigate();
  const list = useGlide<HTMLUListElement>();
  const [search, setSearch] = useState("");
  const text = search.trim().toLowerCase();
  const { shown, query } = useReveal(org.members.filter((m) => `${m.name} ${m.email} ${m.position}`.toLowerCase().includes(text)));
  const positions = org.members.map((m) => m.position);
  useTitle("Members", org.name);

  const queryKey = ["org", org.slug];
  const changeMembers = (change: (members: OrgMember[]) => OrgMember[]) =>
    changeNow<Org>(client, queryKey, (old) => ({ ...old, members: change(old.members) }));
  const failed = (error: Error, _change: unknown, undo?: () => void) => {
    toast.error(error.message);
    undo?.();
  };
  const change = useMutation({
    mutationFn: ({ id, ...change_ }: { id: string; role?: OrgRole; position?: string }) => api.changeOrgMember(org.slug, id, change_),
    onMutate: ({ id, ...change_ }) => changeMembers((all) => all.map((m) => (m.id === id ? { ...m, ...change_ } : m))),
    onSuccess: (updated, { position }) => {
      client.setQueryData(queryKey, updated);
      if (position !== undefined) client.invalidateQueries({ queryKey: ["project"] });
    },
    onError: failed,
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.removeOrgMember(org.slug, id),
    // Leaving waits for the server, because the page itself goes away with it.
    onMutate: async (id) => (id === me.id ? () => {} : changeMembers((all) => all.filter((m) => m.id !== id))),
    onSuccess: async (_none, id) => {
      if (id !== me.id) return client.invalidateQueries({ queryKey: ["project"] });
      await client.invalidateQueries({ queryKey: ["orgs"] });
      navigate("/", { replace: true });
    },
    onError: failed,
  });
  const owners = org.members.filter((m) => m.role === "owner").length;

  return (
    <>
      <PageHead title="Members">{isAdmin && <ExportButton onExport={() => download(`/orgs/${org.slug}/members/export`)} />}</PageHead>
      <Input type="search" className="mb-4 sm:max-w-xs" aria-label="Search members" placeholder="Search name, email or position" value={search} onChange={(e) => setSearch(e.target.value)} />
      {shown.length === 0 && <Empty>Nobody matches “{search.trim()}”.</Empty>}
      <ul ref={list} className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {shown.map((m) => {
          const onlyOwner = m.role === "owner" && owners === 1;
          const canChange = !onlyOwner && (isOwner || (isAdmin && m.role !== "owner"));
          return (
            <li key={m.id} className="flex flex-wrap items-center gap-3 bg-card px-4 py-3 transition-colors hover:bg-muted/40 lg:grid lg:grid-cols-[auto_minmax(0,1fr)_11rem_19rem_5.5rem]">
              <Person person={m} size="lg" />
              <span className="grid min-w-48 flex-1 break-words">
                <span className="font-medium">{m.name}{m.id === me.id && " (you)"}</span>
                <span className="text-muted-foreground">{m.email}</span>
              </span>
              {isAdmin || m.id === me.id
                ? <PositionInPlace name={m.name} value={m.position} used={positions} onSave={(position) => change.mutate({ id: m.id, position })} />
                : <span className="w-44 text-muted-foreground">{m.position}</span>}
              <NativeSelect
                aria-label={`Role for ${m.name}`} value={m.role} disabled={!canChange}
                title={onlyOwner ? "An organisation needs at least one owner" : undefined}
                onChange={(e) => change.mutate({ id: m.id, role: e.target.value as OrgRole })}
              >
                {ROLES.filter((r) => isOwner || r.id !== "owner" || m.role === "owner").map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
              </NativeSelect>
              {m.id === me.id ? onlyOwner ? <span /> : (
                <ConfirmButton
                  label="Leave" title={`Leave ${org.name}?`} action="Leave organisation"
                  description="You lose access to all its projects, and items assigned to you become unassigned. Coming back takes a new invitation."
                  onConfirm={() => remove.mutate(m.id)}
                />
              ) : !canChange ? <span /> : (
                <ConfirmButton
                  label="Remove" title={`Remove ${m.name} from ${org.name}?`} action="Remove"
                  description="They lose access to all its projects at once, and items assigned to them become unassigned."
                  onConfirm={() => remove.mutate(m.id)}
                />
              )}
            </li>
          );
        })}
      </ul>
      <LoadMore query={query} skeleton={null} />
      {isAdmin && <Invitations />}
    </>
  );
}

function Invitations() {
  const { org } = useOrg();
  const client = useQueryClient();
  const queryKey = ["invitations", org.slug];
  const list = useGlide<HTMLUListElement>();
  const [link, setLink] = useState<{ email: string; url: string; mailed: boolean } | null>(null);
  const [importing, setImporting] = useState(false);
  const settings = useServerSettings().data;
  const invitations = useQuery({ queryKey, queryFn: () => api.invitations(org.slug) });
  const invite = useMutation({
    mutationFn: (body: { email: string; role: OrgRole; position: string }) => api.invite(org.slug, body),
    onSuccess: ({ token, email, mailed }) => {
      setLink({ email, mailed, url: `${window.location.origin}/join/${token}` });
      client.invalidateQueries({ queryKey });
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.revokeInvitation(org.slug, id),
    onMutate: (id) => {
      setLink(null);
      return changeNow<Invitation[]>(client, queryKey, (all) => all.filter((i) => i.id !== id));
    },
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const element = event.currentTarget;
    const form = new FormData(element);
    setLink(null);
    invite.mutate({ email: String(form.get("email")), role: form.get("role") as OrgRole, position: String(form.get("position")) }, { onSuccess: () => element.reset() });
  }

  async function copy(url: string) {
    try {
      await navigator.clipboard.writeText(url);
      toast.success("Link copied");
    } catch {
      toast.error("The browser didn't allow copying. Select the link and copy it yourself.");
    }
  }

  return (
    <section className="mt-8 grid gap-4">
      <div>
        <h2 className="text-base font-medium">Invite someone</h2>
        <p className="text-muted-foreground">You get a private link to send them. It works once, for that address, within 7 days.</p>
      </div>
      <form onSubmit={onSubmit} className="grid max-w-4xl items-end gap-4 sm:grid-cols-[1fr_12rem_16rem_auto]">
        <Field label="Email"><Input name="email" type="email" required maxLength={254} /></Field>
        <Field label="Position (optional)"><PositionField name="position" used={org.members.map((m) => m.position)} /></Field>
        <Field label="Role">
          <NativeSelect className="w-full" name="role" defaultValue="member">
            {ROLES.filter((r) => r.id !== "owner").map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
          </NativeSelect>
        </Field>
        <Button type="submit" pending={invite.isPending}>Create link</Button>
      </form>
      <p className="text-muted-foreground">Many people at once? <button type="button" className="text-primary underline underline-offset-2" onClick={() => setImporting(true)}>Invite them from a CSV file</button>.</p>
      {importing && <Suspense><PeopleImport slug={org.slug} members={org.members} mailed={settings?.mail ?? false} onClose={() => setImporting(false)} /></Suspense>}
      {invite.isError && (
        <ErrorText>
          {invite.error.message}{" "}
          {invite.error instanceof ApiError && invite.error.code === "plan_limit" && <Link to="../plan" className="underline">See plans</Link>}
        </ErrorText>
      )}
      {link && (
        <div className="grid max-w-3xl animate-in gap-2 rounded-lg border border-primary/40 bg-primary/5 p-4 duration-200 fade-in-0 slide-in-from-top-1">
          <p>{link.mailed ? <>An email is on its way to <span className="font-medium">{link.email}</span>. You can also pass on the link yourself, which is shown only now.</> : <>Send this link to <span className="font-medium">{link.email}</span>{settings?.mail && ", as no email went out"}. It is shown only now.</>}</p>
          <div className="flex gap-2">
            <Input readOnly aria-label="Invitation link" className="bg-background" value={link.url} onFocus={(e) => e.target.select()} />
            <Button onClick={() => copy(link.url)}><CopyIcon /> Copy</Button>
          </div>
        </div>
      )}
      {invitations.isPending && <ListSkeletons count={1} />}
      {invitations.isError && <ErrorText>{invitations.error.message}</ErrorText>}
      {invitations.data && <ul ref={list} aria-label="Open invitations" className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {invitations.data.map((i) => (
          <li key={i.id} className="flex flex-wrap items-center gap-3 bg-card px-4 py-3">
            <span className="grid min-w-48 flex-1 break-words">
              <span className="font-medium">{i.email}</span>
              <span className="text-muted-foreground">Invited as {i.position ? `${i.position}, ${i.role},` : i.role} by {i.invited_by}, until {formatMoment(i.expires_at)}</span>
            </span>
            <Button variant="ghost" size="sm" className="text-destructive hover:text-destructive" onClick={() => revoke.mutate(i.id)}>Withdraw</Button>
          </li>
        ))}
      </ul>}
    </section>
  );
}
