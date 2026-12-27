import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRightIcon, CheckIcon, ClockIcon, GitPullRequestIcon, MessageSquareIcon, TriangleAlertIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import type { User } from "../../api";
import { code } from "../../code";
import type { Pull, PullStatus, Vote } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { Diff } from "../../Diff";
import { useTitle } from "../../hooks";
import { ListSkeletons, LoadMore } from "../../loading";
import { WriteButton } from "../../ai/Write";
import { splitPath } from "../../api";
import { MentionBox } from "../../MentionBox";
import { mentionedIn } from "../../mentions";
import { MultiSelect } from "../../MultiSelect";
import { PullIcon, pullLook } from "../../PullIcon";
import { memberOptions } from "../../SearchSelect";
import { Empty, ErrorText, Field, Person } from "../../ui";
import { useRepo, useVersions } from "./CodeShell";
import { CommitList } from "./Commits";
import { VersionSelect } from "./Files";

/** A reviewer with a mark for how they voted. */
export function Reviewer({ person, vote }: { person: Pick<User, "name" | "photo"> | null; vote: Vote | null }) {
  return (
    <span className="relative inline-grid" title={`${person?.name ?? "Former member"}: ${vote === "approved" ? "approved" : vote === "waiting" ? "waiting for changes" : "no answer yet"}`}>
      <Person person={person} />
      {vote && (
        <span key={vote} className={cn("absolute -right-1 -bottom-1 grid size-4 animate-in place-items-center rounded-full text-white ring-2 ring-background duration-200 zoom-in-50", vote === "approved" ? "bg-emerald-600" : "bg-amber-600")}>
          {vote === "approved" ? <CheckIcon className="size-2.5" strokeWidth={4} aria-label="approved" /> : <ClockIcon className="size-2.5" strokeWidth={3} aria-label="waiting for changes" />}
        </span>
      )}
    </span>
  );
}

const VIEWS: { id: PullStatus; label: string; none: string }[] = [
  { id: "open", label: "Open", none: "No open pull requests. They are how changes on a branch get looked at and merged." },
  { id: "merged", label: "Merged", none: "Nothing has been merged yet." },
  { id: "closed", label: "Closed", none: "No pull request was closed without merging." },
];

export function Pulls() {
  const { path, project, canEdit } = useProject();
  const repo = useRepo();
  const [params, setParams] = useSearchParams();
  const view = VIEWS.find((v) => v.id === params.get("status")) ?? VIEWS[0]!;
  const query = useInfiniteQuery({
    queryKey: ["pulls", path, repo.name, view.id],
    queryFn: ({ pageParam }) => code.pulls(path, repo.name, view.id, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
  });
  useTitle("Pull requests", repo.name);
  const members = new Map(project.members.map((m) => [m.id, m]));
  const pulls = query.data?.pages.flatMap((p) => p.items) ?? [];
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <div role="group" aria-label="Show" className="flex gap-1 rounded-full bg-muted p-0.5">
          {VIEWS.map((v) => <Button key={v.id} size="sm" variant="ghost" aria-pressed={v === view} className={cn(v === view && "bg-background shadow-xs hover:bg-background")} onClick={() => setParams({ status: v.id }, { replace: true })}>{v.label}</Button>)}
        </div>
        {canEdit && <Button asChild className="ml-auto"><Link to="new" relative="path"><GitPullRequestIcon /> New pull request</Link></Button>}
      </div>
      {query.isPending && <ListSkeletons round />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && pulls.length === 0 && <Empty>{view.none}</Empty>}
      <ul className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {pulls.map((pull) => (
          <li key={pull.number} className="flex flex-wrap items-center gap-3 px-3 py-2.5 transition-colors hover:bg-muted/40">
            <PullIcon pull={pull} />
            <span className="grid min-w-56 flex-1">
              <Link to={String(pull.number)} relative="path" className="font-medium break-words hover:underline">{pull.title}</Link>
              <span className="flex flex-wrap items-center gap-x-1.5 text-xs text-muted-foreground">
                !{pull.number} by {pull.author_name}, <time dateTime={pull.updated_at} title={formatMoment(pull.updated_at)}>{formatAgo(pull.updated_at)}</time>
                <BranchPair {...pull} />
              </span>
            </span>
            {pull.comment_count > 0 && <span className="flex items-center gap-1 text-xs text-muted-foreground tabular-nums"><MessageSquareIcon className="size-3.5" aria-label="Comments" /> {pull.comment_count}</span>}
            <span className="flex gap-1.5">{pull.reviewers.map((r) => <Reviewer key={r.user_id} person={members.get(r.user_id) ?? null} vote={r.vote} />)}</span>
          </li>
        ))}
      </ul>
      <LoadMore query={query} skeleton={<ListSkeletons round count={2} />} />
    </div>
  );
}

export function BranchPair({ source, target }: { source: string; target: string }) {
  const name = "max-w-56 truncate rounded-md bg-muted px-1.5 py-0.5 font-mono text-xs";
  return (
    <span className="inline-flex min-w-0 items-center gap-1">
      <span className={name} title={source}>{source}</span><ArrowRightIcon className="size-3 shrink-0" aria-label="into" /><span className={name} title={target}>{target}</span>
    </span>
  );
}

export function NewPull() {
  const { path, project, me } = useProject();
  const repo = useRepo();
  const client = useQueryClient();
  const navigate = useNavigate();
  const versions = useVersions(repo.name);
  const [params, setParams] = useSearchParams();
  const source = params.get("source") ?? "";
  const target = params.get("target") ?? repo.default_branch;
  const ready = source !== "" && source !== target;
  const compared = useQuery({ queryKey: ["code", path, repo.name, "compare", source, target], queryFn: () => code.compare(path, repo.name, source, target), enabled: ready });
  const [title, setTitle] = useState<string | null>(null);
  const [description, setDescription] = useState("");
  const [reviewers, setReviewers] = useState<string[]>([]);
  const create = useMutation({
    mutationFn: (draft: boolean) => code.createPull(path, repo.name, { title: shownTitle, description, mentions: mentionedIn(description, project.members), source, target, draft, reviewers }),
    onSuccess: (pull) => {
      client.setQueryData(["pull", path, repo.name, pull.number], pull);
      for (const name of ["pulls", "item-code"]) client.invalidateQueries({ queryKey: [name, path] });
      navigate(`../${pull.number}`, { relative: "path" });
    },
  });
  useTitle("New pull request", repo.name);
  const commits = compared.data?.commits ?? [];
  // With a single commit, its message usually says it all.
  const shownTitle = title ?? (commits.length === 1 ? commits[0]!.subject : ready ? source.split("/").at(-1)!.replace(/[-_]+/g, " ") : "");
  const set = (name: string, value: string) => setParams((current) => { current.set(name, value); return current; }, { replace: true });
  const nothing = ready && compared.data && commits.length === 0;
  const waiting = (versions.data?.branches ?? []).filter((b) => b.name !== target && b.ahead > 0).slice(0, 5);

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const button = (event.nativeEvent as SubmitEvent).submitter as HTMLButtonElement | null;
    create.mutate(button?.value === "draft");
  }

  return (
    <div className="space-y-5">
      <h1 className="text-xl font-semibold">New pull request</h1>
      <div className="flex flex-wrap items-center gap-2">
        Merge <VersionSelect tags={false} label="Branch to merge" value={source} onChange={(value) => set("source", value)} />
        into <VersionSelect tags={false} label="Branch to merge into" value={target} onChange={(value) => set("target", value)} />
      </div>
      {!source && (waiting.length > 0
        ? <div className="space-y-2"><p className="text-muted-foreground">Branches with changes that are not in {target}:</p><div className="flex flex-wrap gap-2">{waiting.map((b) => <Button key={b.name} variant="outline" onClick={() => set("source", b.name)}>{b.name}</Button>)}</div></div>
        : <Empty>Choose the branch that has your changes.</Empty>)}
      {source !== "" && source === target && <Empty>Choose two different branches.</Empty>}
      {ready && compared.isPending && <ListSkeletons />}
      {compared.isError && <ErrorText>{compared.error.message}</ErrorText>}
      {nothing && <Empty>{target} already has everything that is in {source}.</Empty>}
      {ready && compared.data && commits.length > 0 && (
        <>
          <form onSubmit={onSubmit} className="grid max-w-3xl gap-4 rounded-lg border bg-card p-4 shadow-xs">
            <Field label="Title"><Input required maxLength={200} value={shownTitle} onChange={(e) => setTitle(e.target.value)} /></Field>
            <div className="grid gap-1.5">
              <div className="flex min-h-7 items-center justify-between gap-2"><label htmlFor="pull-description" className="font-medium">Description (optional)</label><WriteButton org={splitPath(path).org} part="pulls" kind="pull_text" about={() => ({ project: project.key, repo: repo.name, source, target })} current={description} onUse={setDescription} hint="Why this change? The rest comes from the code." /></div>
              <MentionBox id="pull-description" rows={5} maxLength={20000} placeholder={`What changes, and why? Type @ to mention someone. ${project.key}-12 links a work item.`} value={description} people={project.members} onChange={setDescription} />
            </div>
            <Field label="Reviewers"><MultiSelect label="Reviewers" empty="Nobody yet" values={reviewers} onChange={setReviewers} options={memberOptions(project.members.filter((m) => m.id !== me.id && m.role !== "viewer"))} /></Field>
            {compared.data.conflicts.length > 0 && <Conflicts files={compared.data.conflicts} target={target} />}
            {create.isError && <ErrorText>{create.error.message}</ErrorText>}
            <div className="flex justify-end gap-2">
              <Button type="submit" variant="outline" value="draft" disabled={create.isPending}>Create as draft</Button>
              <Button type="submit" pending={create.isPending}>Create pull request</Button>
            </div>
          </form>
          <CommitList commits={commits} base="../../commits" />
          <Diff files={compared.data.files} cut={compared.data.cut} />
        </>
      )}
    </div>
  );
}

export function Conflicts({ files, target }: { files: string[]; target: string }) {
  return (
    <div className="flex gap-2.5 rounded-lg border border-amber-200 bg-amber-50 p-3">
      <TriangleAlertIcon className="mt-0.5 size-4 shrink-0 text-amber-700" aria-hidden="true" />
      <div className="min-w-0 space-y-1">
        <p className="font-medium">Both branches changed the same lines</p>
        <p>Merge {target} into this branch on your computer, settle these files, and push again.</p>
        <ul className="font-mono text-xs break-all">{files.slice(0, 20).map((file) => <li key={file}>{file}</li>)}{files.length > 20 && <li>and {files.length - 20} more</li>}</ul>
      </div>
    </div>
  );
}

export function PullBadge({ pull }: { pull: Pick<Pull, "status" | "draft"> }) {
  const { icon: Icon, label, badge } = pullLook(pull);
  return <Badge key={label} className={cn("h-6 animate-in px-2.5 duration-200 zoom-in-90 fade-in-0", badge)}><Icon /> {label}</Badge>;
}
