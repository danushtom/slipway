import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { Link, Outlet, useLocation, useOutletContext, useParams } from "react-router";
import { AssistantButton, AssistantPanel } from "../ai/Panel";
import { api } from "../api";
import type { Org, User } from "../api";
import { ListSkeletons } from "../loading";
import { TabNav } from "../TabNav";
import { TopBar } from "./TopBar";

const LAST_ORG = "slipway:org";

export function lastOrg() {
  try {
    return localStorage.getItem(LAST_ORG);
  } catch {
    return null;
  }
}

/** Remembers which organisation to open next time. */
export function useRememberOrg(slug: string | undefined) {
  useEffect(() => {
    if (!slug) return;
    try {
      localStorage.setItem(LAST_ORG, slug);
    } catch {
      // Storage can be full or switched off; the first organisation opens instead.
    }
  }, [slug]);
}

export interface OrgContext {
  me: User;
  org: Org;
  isAdmin: boolean;
  isOwner: boolean;
}

export const useOrg = () => useOutletContext<OrgContext>();

export function OrgShell({ me }: { me: User }) {
  const slug = (useParams().org ?? "").toLowerCase();
  const { pathname } = useLocation();
  const org = useQuery({ queryKey: ["org", slug], queryFn: () => api.org(slug) });
  useRememberOrg(org.data?.slug);
  const isOwner = org.data?.role === "owner";
  const isAdmin = isOwner || org.data?.role === "admin";
  const context: OrgContext | undefined = org.data && { me, org: org.data, isAdmin, isOwner };

  return (
    <div className="flex h-dvh flex-col overflow-hidden">
      <TopBar me={me} org={slug} tools={org.data && <AssistantButton org={slug} />}>
        <TabNav label="Organisation" tabs={[["", "Overview"], ["projects", "Projects"], ["members", "Members"], ["plan", "Plan"], ...(isAdmin ? [["ai", "AI"], ["audit", "Audit log"], ["settings", "Settings"]] as [string, string][] : [])]} />
      </TopBar>
      <div className="flex min-h-0 flex-1">
      <main key={pathname} id="main" tabIndex={-1} className="min-w-0 flex-1 animate-in overflow-y-auto p-4 text-sm duration-200 outline-none fade-in-0 slide-in-from-bottom-1">
        {org.isPending && <ListSkeletons />}
        {org.isError && <p className="text-center">{org.error.message} <Link to="/" className="text-primary underline">Go to your projects</Link></p>}
        {context && <Outlet context={context} />}
      </main>
      {org.data && <AssistantPanel org={slug} />}
      </div>
    </div>
  );
}
