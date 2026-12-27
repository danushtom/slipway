import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckIcon } from "lucide-react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { cn } from "@/lib/utils";
import { useAi } from "../ai/api";
import { api } from "../api";
import type { Org, PlanId } from "../api";
import { useTitle } from "../hooks";
import { changeNow } from "../pending";
import { formatSize } from "../sizes";
import { Count, PageHead } from "../ui";
import { useOrg } from "./OrgShell";

const NAMES: Record<PlanId, string> = { free: "Free", team: "Team", business: "Business" };

function Usage({ label, used, limit, format = String }: { label: string; used: number; limit: number | null; format?: (n: number) => string }) {
  return (
    <div className="grid gap-2 rounded-lg border bg-card p-4 shadow-xs">
      <p className="flex justify-between"><span className="font-medium">{label}</span><Count value={limit === null ? `${format(used)}, no limit` : `${format(used)} of ${format(limit)}`} className="text-muted-foreground" /></p>
      <Progress value={limit ? Math.min(100, (used / limit) * 100) : 0} aria-label={label} />
    </div>
  );
}

export function PlanPage() {
  const { org, isAdmin, isOwner } = useOrg();
  const ai = useAi(org.slug).state?.ready;
  const client = useQueryClient();
  const invitations = useQuery({ queryKey: ["invitations", org.slug], queryFn: () => api.invitations(org.slug), enabled: isAdmin });
  const change = useMutation({
    mutationFn: (plan: PlanId) => api.changePlan(org.slug, plan),
    onMutate: (plan) => changeNow<Org>(client, ["org", org.slug], (old) => ({ ...old, plan })),
    onSuccess: (updated) => {
      client.setQueryData(["org", org.slug], updated);
      client.invalidateQueries({ queryKey: ["orgs"] });
      toast.success(`You're now on the ${NAMES[updated.plan]} plan`);
    },
    onError: (error, _plan, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  const current = org.plans.find((p) => p.id === org.plan);
  const waiting = invitations.data?.length ?? 0;
  useTitle("Plan", org.name);

  return (
    <>
      <PageHead title="Plan" />
      <section aria-label="Usage" className={cn("grid gap-3", org.build_machines ? "sm:grid-cols-2 xl:grid-cols-4" : "sm:grid-cols-3")}>
        <Usage label={waiting ? `People, with ${waiting} invited` : "People"} used={org.members.length + waiting} limit={current?.people ?? null} />
        <Usage label="Projects" used={org.project_count} limit={current?.projects ?? null} />
        <Usage label="Files" used={org.storage_bytes} limit={current?.storage ?? null} format={formatSize} />
        {org.build_machines && <Usage label="Build minutes this month" used={org.build_machines.used_minutes} limit={current?.build_minutes ?? null} />}
      </section>
      <ul className="mt-6 grid gap-3 sm:grid-cols-3">
        {org.plans.map((plan) => {
          const active = plan.id === org.plan;
          return (
            <li key={plan.id} className={cn("grid content-between gap-6 rounded-xl border bg-card p-5 shadow-xs transition-[border-color,box-shadow,translate] duration-200", active ? "border-primary ring-3 ring-primary/15" : "hover:-translate-y-0.5 hover:shadow-md")}>
              <div>
                <h2 className="mb-3 flex items-center justify-between text-base font-semibold">{NAMES[plan.id]}{active && <Badge>Current</Badge>}</h2>
                <ul className="grid gap-1.5">
                  {[`${plan.people ?? "Unlimited"} people`, `${plan.projects ?? "Unlimited"} projects`, plan.storage === null ? "Unlimited files" : `${formatSize(plan.storage)} of files`,
                    ...(org.build_machines ? [`${plan.build_minutes.toLocaleString()} build minutes a month`, `${plan.builds_at_once} ${plan.builds_at_once === 1 ? "job" : "jobs"} at a time on our machines`] : []),
                    ...(ai ? [`${plan.answers} AI answers a month for each person`] : [])].map((line) => (
                    <li key={line} className="flex items-center gap-2"><CheckIcon className="size-4 text-primary" aria-hidden="true" /> {line}</li>
                  ))}
                </ul>
              </div>
              {isOwner && org.plan_changes && !active && (
                <Button variant="outline" disabled={change.isPending} onClick={() => change.mutate(plan.id)}>Switch to {NAMES[plan.id]}</Button>
              )}
            </li>
          );
        })}
      </ul>
      {org.build_machines && <p className="mt-4 text-muted-foreground">Jobs on runners of your own don't use up any minutes{org.plan === "free" ? ", and all free organisations of one owner share theirs" : ""}.</p>}
      <p className="mt-4 text-muted-foreground">
        {!isOwner ? "Only an owner can change the plan."
          : org.plan_changes ? "No payment is taken: this server has no payment provider connected."
          : "To change plan, contact whoever runs this server."}
      </p>
    </>
  );
}
