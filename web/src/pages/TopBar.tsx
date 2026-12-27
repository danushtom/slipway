import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { PlusIcon } from "lucide-react";
import { useState } from "react";
import type { ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { api } from "../api";
import type { Me, User } from "../api";
import { NotificationBell } from "../NotificationBell";
import { SearchSelect } from "../SearchSelect";
import { TokensDialog } from "../TokensDialog";
import { Person } from "../ui";
import { ProfileDialog } from "./ProfileDialog";
import { useServerSettings } from "./SignIn";

export function useSignOut(goTo = "/") {
  const client = useQueryClient();
  return useMutation({
    mutationFn: api.signOut,
    onSuccess: () => {
      // Drop everything cached, so the next person on this browser cannot see it.
      client.clear();
      window.location.assign(goTo);
    },
    onError: (error) => toast.error(error.message),
  });
}

const NEW = "+new";

function OrgSwitcher({ current }: { current: string }) {
  const navigate = useNavigate();
  const orgs = useQuery({ queryKey: ["orgs"], queryFn: api.orgs });
  const badge = (name: string) => (
    <span aria-hidden="true" data-letter={name[0]?.toUpperCase()} className="inline-grid size-5 shrink-0 place-items-center rounded-md bg-primary/10 text-xs font-semibold text-primary before:content-[attr(data-letter)]" />
  );
  return (
    <SearchSelect
      label="Organisation" className="max-w-52 max-sm:max-w-32 border-transparent px-2 font-medium" value={current}
      selected={{ value: current, label: current, icon: badge(current) }}
      options={[
        ...(orgs.data ?? []).map((o) => ({ value: o.slug, label: o.name, icon: badge(o.name) })),
        { value: NEW, label: "New organisation", icon: <PlusIcon /> },
      ]}
      onChange={(value) => navigate(value === NEW ? "/new" : `/o/${value}`)}
    />
  );
}

/** Reminds people to confirm their address, where the server can send email. */
function ConfirmReminder() {
  const me = useQuery<Me | null>({ queryKey: ["me"], queryFn: api.me, enabled: false }).data;
  const settings = useServerSettings().data;
  const send = useMutation({ mutationFn: api.sendConfirmation, onError: (error) => toast.error(error.message) });
  if (!me || me.verified || !settings?.mail) return null;
  return (
    <p className="order-last -mx-4 flex w-screen flex-wrap items-center justify-center gap-x-2 border-t bg-amber-50 px-4 py-1.5 text-center">
      {send.isSuccess ? <>A new link is on its way to {me.email}.</> : <>Confirm your email address with the link sent to {me.email}. <Button variant="link" size="sm" className="h-auto p-0" pending={send.isPending} onClick={() => send.mutate()}>Send it again</Button></>}
    </p>
  );
}

export function TopBar({ me, org, tools, children }: { me: User; org?: string; /** Beside the bell. */ tools?: ReactNode; children?: ReactNode }) {
  const [editing, setEditing] = useState(false);
  const [tokens, setTokens] = useState(false);
  const signOut = useSignOut();
  const settings = useServerSettings().data;
  return (
    <header className="flex min-h-12 flex-wrap items-center gap-x-4 border-b px-4 text-sm max-lg:gap-x-3 max-sm:gap-x-2">
      <a href="#main" className="sr-only focus:not-sr-only focus:absolute focus:z-50 focus:rounded-md focus:bg-background focus:px-3 focus:py-2 focus:shadow-md">Skip to content</a>
      <Link to="/" aria-label="Slipway, home" className="flex h-12 items-center gap-2 font-semibold">
        <img src="/mark.svg" alt="" className="size-5" /> <span className={org && "max-md:hidden"}>Slipway</span>
      </Link>
      {org && <OrgSwitcher current={org} />}
      {children}
      <div className="ml-auto flex items-center gap-2 max-sm:gap-1">
        {tools}
        <NotificationBell />
        <DropdownMenu>
          <DropdownMenuTrigger aria-label={`Your account, ${me.name}`} className="grid rounded-full transition duration-150 outline-none hover:ring-3 hover:ring-primary/20 active:scale-95 focus-visible:ring-3 focus-visible:ring-ring/50">
            <Person person={me} />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-56">
            <DropdownMenuLabel className="grid font-normal break-words">
              <span className="font-medium text-foreground">{me.name}</span>
              <span className="text-muted-foreground">{me.email}</span>
            </DropdownMenuLabel>
            <DropdownMenuSeparator />
            <DropdownMenuItem onSelect={() => setEditing(true)}>Your profile</DropdownMenuItem>
            <DropdownMenuItem asChild><Link to="/ai">AI apps</Link></DropdownMenuItem>
            <DropdownMenuItem onSelect={() => setTokens(true)}>Access tokens</DropdownMenuItem>
            <DropdownMenuItem asChild><Link to="/legal">{settings?.legal ? "Terms and privacy" : "Open source"}</Link></DropdownMenuItem>
            <DropdownMenuItem disabled={signOut.isPending} onSelect={() => signOut.mutate()}>Sign out</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      <ConfirmReminder />
      {tokens && <TokensDialog onClose={() => setTokens(false)} />}
      {editing && <ProfileDialog me={me} onClose={() => setEditing(false)} />}
    </header>
  );
}
