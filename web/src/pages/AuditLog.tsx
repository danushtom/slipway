import { useInfiniteQuery } from "@tanstack/react-query";
import { orgApi } from "../orgApi";
import type { AuditEntry } from "../orgApi";
import { formatMoment } from "../dates";
import { ExportButton, download } from "../exporting";
import { useTitle } from "../hooks";
import { ListSkeletons, LoadMore } from "../loading";
import { Empty, ErrorText, PageHead } from "../ui";
import { useOrg } from "./OrgShell";

const WHAT: Record<string, string> = {
  "org.renamed": "renamed the organisation to",
  "ai.on": "turned on AI", "ai.off": "turned off AI", "ai.parts": "chose the parts of AI:", "ai_apps.on": "allowed AI apps from outside", "ai_apps.off": "no longer allows AI apps from outside",
  "org.plan": "switched to the plan",
  "org.build_machines": "set the use of our build machines to",
  "member.invited": "invited",
  "member.uninvited": "took back an invitation",
  "member.joined": "joined as",
  "member.role": "changed the role of",
  "member.position": "changed the position of",
  "member.removed": "removed",
  "project.created": "created the project",
  "project.deleted": "deleted the project",
  "project.access": "gave access to",
  "project.removed": "removed",
  "project.imported": "imported items:",
  "project.exported": "took out everything from",
  "repo.created": "created the repository",
  "repo.changed": "changed settings of the repository",
  "repo.deleted": "deleted the repository",
  "secret.set": "set the secret",
  "secret.deleted": "deleted the secret",
  "environment.changed": "changed the environment",
  "environment.deleted": "deleted the environment",
  "runner.added": "added the runner",
  "runner.removed": "removed the runner",
  "hook.added": "added a webhook to",
  "hook.changed": "changed a webhook to",
  "hook.removed": "removed a webhook to",
};

const sayEntry = ({ action, target }: Pick<AuditEntry, "action" | "target">) => [WHAT[action] ?? action, target];

export function AuditLog() {
  const { org, isAdmin } = useOrg();
  const query = useInfiniteQuery({
    queryKey: ["audit", org.slug],
    queryFn: ({ pageParam }) => orgApi.audit(org.slug, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
    enabled: isAdmin,
  });
  useTitle("Audit log", org.name);
  if (!isAdmin) return <p>Only owners and admins can see the audit log.</p>;
  const entries = query.data?.pages.flatMap((p) => p.items) ?? [];
  return (
    <>
      <PageHead title="Audit log"><ExportButton onExport={() => download(`/orgs/${org.slug}/audit/export`)} /></PageHead>
      <p className="mb-4 text-muted-foreground">Who changed people, access and settings. Entries are kept for two years and can't be changed.</p>
      {query.isPending && <ListSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && entries.length === 0 && <Empty>Nothing has changed yet.</Empty>}
      <ol className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {entries.map((entry) => {
          const [what, target] = sayEntry(entry);
          return (
            <li key={entry.id} className="flex flex-wrap items-baseline gap-x-4 gap-y-0.5 px-4 py-2.5">
              <time dateTime={entry.at} className="w-44 shrink-0 text-xs text-muted-foreground tabular-nums">{formatMoment(entry.at)}</time>
              <span className="min-w-0 flex-1 break-words"><span className="font-medium">{entry.actor_name}</span> {what} <span className="font-medium">{target}</span></span>
            </li>
          );
        })}
      </ol>
      <LoadMore query={query} skeleton={<ListSkeletons count={2} />} />
    </>
  );
}
