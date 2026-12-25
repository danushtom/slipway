import { useQuery } from "@tanstack/react-query";
import { BanIcon, CircleCheckIcon, CircleDashedIcon, CircleSlashIcon, CircleXIcon, ClockIcon, HandIcon, LoaderCircleIcon } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useEffect, useState } from "react";
import { Link } from "react-router";
import type { ProjectPath } from "./api";
import { cn } from "./lib/utils";
import { duration, runs } from "./runs";
import type { Progress } from "./runs";

const LOOKS: Record<Progress, { icon: LucideIcon; label: string; color: string }> = {
  waiting: { icon: CircleDashedIcon, label: "Waiting for other jobs", color: "text-neutral-400" },
  approval: { icon: HandIcon, label: "Waiting for approval", color: "text-amber-600" },
  queued: { icon: ClockIcon, label: "Waiting for a runner", color: "text-sky-600" },
  running: { icon: LoaderCircleIcon, label: "Running", color: "text-sky-600" },
  passed: { icon: CircleCheckIcon, label: "Passed", color: "text-emerald-600" },
  failed: { icon: CircleXIcon, label: "Failed", color: "text-red-600" },
  canceled: { icon: BanIcon, label: "Stopped", color: "text-neutral-500" },
  skipped: { icon: CircleSlashIcon, label: "Skipped", color: "text-neutral-400" },
};

export const statusLabel = (status: Progress) => LOOKS[status].label;

export function RunIcon({ status, className }: { status: Progress; className?: string }) {
  const { icon: Icon, label, color } = LOOKS[status];
  return <Icon key={status} role="img" aria-label={label} className={cn("size-4 shrink-0", color, status === "running" ? "animate-spin" : "animate-in duration-200 zoom-in-50", className)} />;
}

/** How long something took, or has been going on. */
export function Took({ from, to }: { from: string | null; to: string | null }) {
  const [, tick] = useState(0);
  const going = from !== null && to === null;
  useEffect(() => {
    if (!going) return;
    const timer = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(timer);
  }, [going]);
  return from && <span className="tabular-nums">{duration(from, to)}</span>;
}

/** The newest run for a commit, as a link. Shows nothing where there is none. */
export function CommitRun({ path, repo, sha }: { path: ProjectPath; repo: string; sha: string }) {
  const query = useQuery({ queryKey: ["runs", path, { repo, sha }], queryFn: () => runs.list(path, { repo, sha }, null) });
  const run = query.data?.items[0];
  if (!run) return null;
  return (
    <Link to={`/o/${path.replace("/", "/p/")}/pipelines/${run.number}`} className="inline-flex items-center gap-1.5 text-foreground hover:underline">
      <RunIcon status={run.status} /> {run.name} #{run.number}
    </Link>
  );
}
