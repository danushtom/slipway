import { GitMergeIcon, GitPullRequestClosedIcon, GitPullRequestDraftIcon, GitPullRequestIcon } from "lucide-react";
import type { Pull } from "./code";
import { cn } from "./lib/utils";

/** How a pull request looks in its current state. */
export function pullLook({ status, draft }: Pick<Pull, "status"> & { draft?: boolean }) {
  if (status === "merged") return { icon: GitMergeIcon, label: "Merged", color: "text-violet-700", badge: "bg-violet-100 text-violet-800" };
  if (status === "closed") return { icon: GitPullRequestClosedIcon, label: "Closed", color: "text-red-700", badge: "bg-red-100 text-red-800" };
  if (draft) return { icon: GitPullRequestDraftIcon, label: "Draft", color: "text-neutral-500", badge: "bg-neutral-100 text-neutral-700" };
  return { icon: GitPullRequestIcon, label: "Open", color: "text-emerald-700", badge: "bg-emerald-100 text-emerald-800" };
}

export function PullIcon({ pull }: { pull: Pick<Pull, "status"> & { draft?: boolean } }) {
  const { icon: Icon, label, color } = pullLook(pull);
  return <Icon role="img" aria-label={label} className={cn("size-4 shrink-0", color)} />;
}
