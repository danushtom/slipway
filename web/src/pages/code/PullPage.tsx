import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { QueryClient } from "@tanstack/react-query";
import { CheckCircle2Icon, CheckIcon, ChevronDownIcon, CircleDashedIcon, ClockIcon, GitMergeIcon, PencilIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { Link, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";
import type { ProjectPath } from "../../api";
import { code, isCurrent, threadsOf } from "../../code";
import type { Changes, Place, PullChange, PullComment, PullDetail, Thread, Vote } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { Diff } from "../../Diff";
import { useGlide, useTitle } from "../../hooks";
import { CommentSkeletons, LineSkeletons, ListSkeletons, PanelSkeleton } from "../../loading";
import { InWords } from "../../ai/InWords";
import { splitPath } from "../../api";
import { Markdown } from "../../Markdown";
import { MentionBox } from "../../MentionBox";
import { mentionedIn } from "../../mentions";
import { MultiSelect } from "../../MultiSelect";
import { changeNow, isPending, pendingId, settle, stableKey } from "../../pending";
import { CommitRun } from "../../RunStatus";
import { memberOptions } from "../../SearchSelect";
import { ConfirmButton, Empty, ErrorText, Person, itemName } from "../../ui";
import { ItemLink } from "../FilterBar";
import { useRepo } from "./CodeShell";
import { CommitList } from "./Commits";
import { BranchPair, Conflicts, PullBadge, Reviewer } from "./Pulls";

interface Here {
  path: ProjectPath;
  repo: string;
  number: number;
}

const pullKey = ({ path, repo, number }: Here) => ["pull", path, repo, number];
const commentsKey = (here: Here) => [...pullKey(here), "comments"];

function refresh(client: QueryClient, { path }: Here) {
  for (const name of ["pulls", "pull", "item-code"]) client.invalidateQueries({ queryKey: [name, path] });
}

/** Changes a pull request on screen at once, and puts it back if the server refuses. */
function usePullChange<T>(here: Here, send: (change: T) => Promise<PullDetail>, show: (pull: PullDetail, change: T) => PullDetail) {
  const client = useQueryClient();
  const queryKey = pullKey(here);
  return useMutation({
    mutationFn: send,
    onMutate: (change: T) => changeNow<PullDetail>(client, queryKey, (pull) => show(pull, change)),
    onSuccess: (pull) => { client.setQueryData(queryKey, pull); },
    onError: (error, _change, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => refresh(client, here),
  });
}

const TABS = [["", "Overview"], ["files", "Files"], ["commits", "Commits"]] as const;

export function PullPage() {
  const { path, project, me, canEdit } = useProject();
  const repo = useRepo();
  const here: Here = { path, repo: repo.name, number: Number(useParams().number) };
  const [params, setParams] = useSearchParams();
  const tab = params.get("tab") ?? "";
  const query = useQuery({ queryKey: pullKey(here), queryFn: () => code.pull(path, repo.name, here.number) });
  const files = useQuery({ queryKey: [...pullKey(here), "files", query.data?.head], queryFn: () => code.pullFiles(path, repo.name, here.number), enabled: !!query.data });
  const comments = useQuery({ queryKey: commentsKey(here), queryFn: () => code.pullComments(path, repo.name, here.number) });
  const members = new Map(project.members.map((m) => [m.id, m]));
  const update = usePullChange<PullChange>(here, (change) => code.updatePull(path, repo.name, here.number, change), (pull, { reviewers, mentions: _mentions, ...change }) => ({
    ...pull, ...change,
    reviewers: reviewers?.map((id) => pull.reviewers.find((r) => r.user_id === id) ?? { user_id: id, vote: null }) ?? pull.reviewers,
  }));
  const vote = usePullChange<Vote | null>(here, (value) => code.vote(path, repo.name, here.number, value), (pull, value) => ({
    ...pull,
    reviewers: pull.reviewers.some((r) => r.user_id === me.id)
      ? pull.reviewers.map((r) => (r.user_id === me.id ? { ...r, vote: value } : r))
      : [...pull.reviewers, { user_id: me.id, vote: value }],
  }));
  useTitle(query.data ? `${query.data.title} (!${here.number})` : "Pull request", repo.name);
  if (query.isPending) return <PanelSkeleton />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  const pull = query.data;
  const isOpen = pull.status === "open";
  const mine = pull.reviewers.find((r) => r.user_id === me.id)?.vote ?? null;
  const canVote = canEdit && isOpen && pull.author_id !== me.id;
  const threads = threadsOf(comments.data ?? []);
  const unresolved = threads.filter((t) => t.root.place && !t.root.resolved).length;

  return (
    <div className="space-y-5">
      <header className="space-y-2.5">
        <Title pull={pull} canEdit={canEdit} onSave={(title) => update.mutate({ title })} />
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-muted-foreground">
          <PullBadge pull={pull} />
          <span className="flex items-center gap-1.5"><Person person={members.get(pull.author_id) ?? { name: pull.author_name, photo: null }} size="xs" /> <span className="font-medium text-foreground">{pull.author_name}</span></span>
          <BranchPair {...pull} />
          <time dateTime={pull.created_at} title={formatMoment(pull.created_at)}>opened {formatAgo(pull.created_at)}</time>
          <CommitRun path={path} repo={repo.name} sha={pull.head} />
          {pull.closed_at && <span>{pull.status} by {pull.closed_by} <time dateTime={pull.closed_at} title={formatMoment(pull.closed_at)}>{formatAgo(pull.closed_at)}</time></span>}
          {canVote && (
            <span className="ml-auto flex gap-2">
              <Button variant={mine === "waiting" ? "secondary" : "outline"} aria-pressed={mine === "waiting"} onClick={() => vote.mutate(mine === "waiting" ? null : "waiting")}><ClockIcon className="text-amber-600" /> {mine === "waiting" ? "Waiting for changes" : "Ask for changes"}</Button>
              <Button variant={mine === "approved" ? "secondary" : "default"} aria-pressed={mine === "approved"} onClick={() => vote.mutate(mine === "approved" ? null : "approved")}><CheckIcon /> {mine === "approved" ? "Approved" : "Approve"}</Button>
            </span>
          )}
        </div>
      </header>
      <div role="tablist" aria-label="Pull request" className="flex gap-5 border-b">
        {TABS.map(([id, label]) => (
          <button
            key={id} type="button" role="tab" id={`pull-tab-${id}`} aria-selected={tab === id} aria-controls="pull-view"
            onClick={() => setParams((current) => { if (id) current.set("tab", id); else current.delete("tab"); return current; }, { replace: true })}
            className={cn("relative h-9 text-muted-foreground transition-colors outline-none after:absolute after:inset-x-0 after:-bottom-px after:h-0.5 after:scale-x-0 after:rounded-full after:bg-primary after:transition-transform after:duration-200 hover:text-foreground focus-visible:rounded-md focus-visible:ring-3 focus-visible:ring-ring/50", tab === id && "font-medium text-foreground after:scale-x-100")}
          >
            {label}{id === "files" && files.data && <span className="ml-1.5 text-xs text-muted-foreground tabular-nums">{files.data.files.length}</span>}
          </button>
        ))}
      </div>
      <div key={tab} role="tabpanel" id="pull-view" aria-labelledby={`pull-tab-${tab}`} className="animate-in duration-200 fade-in-0">
        {tab === "files" ? <FilesView here={here} changes={files.data} error={files.error} threads={threads} canComment={canEdit} />
          : tab === "commits" ? <CommitsView here={here} />
          : (
            <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_19rem]">
              <div className="space-y-6">
                <Description pull={pull} canEdit={canEdit} onSave={(description) => update.mutate({ description, mentions: mentionedIn(description, project.members) })} />
                {isOpen && <InWords org={splitPath(path).org} part="pulls" kind="pull" about={{ project: project.key, repo: repo.name, number: here.number }} title="For reviewers" hint="What this changes, and which places deserve a close look. It approves nothing: that stays with people." action="Look at the changes" />}
                <MergeBox here={here} pull={pull} canEdit={canEdit} onChange={(change) => update.mutate(change)} />
                <section className="space-y-4">
                  <h2 className="font-medium">Discussion{unresolved > 0 && <span className="ml-2 text-xs font-normal text-amber-700">{unresolved} to resolve</span>}</h2>
                  {comments.isPending && <CommentSkeletons />}
                  {comments.isError && !comments.data && <ErrorText>{comments.error.message}</ErrorText>}
                  <Threads here={here} threads={threads} canComment={canEdit} changes={files.data} />
                  {canEdit && <CommentForm here={here} label="Post comment" />}
                </section>
              </div>
              <aside className="space-y-6 rounded-lg border p-4">
                <section className="space-y-2">
                  <h2 className="font-medium">Reviewers</h2>
                  <ul className="space-y-2">
                    {pull.reviewers.map((r) => (
                      <li key={r.user_id} className="flex items-center gap-2.5">
                        <Reviewer person={members.get(r.user_id) ?? null} vote={r.vote} />
                        <span className="min-w-0 flex-1 truncate">{members.get(r.user_id)?.name ?? "Former member"}</span>
                        <span className="text-xs text-muted-foreground">{r.vote === "approved" ? "Approved" : r.vote === "waiting" ? "Waiting" : "No answer yet"}</span>
                      </li>
                    ))}
                  </ul>
                  {canEdit && isOpen ? (
                    <MultiSelect
                      label="Reviewers" empty="Ask someone to review" className="w-full" values={pull.reviewers.map((r) => r.user_id)} onChange={(reviewers) => update.mutate({ reviewers })}
                      options={memberOptions(project.members.filter((m) => m.id !== pull.author_id && m.role !== "viewer"))}
                    />
                  ) : pull.reviewers.length === 0 && <p className="text-muted-foreground">Nobody was asked.</p>}
                </section>
                <LinkedItems pull={pull} canEdit={canEdit} onChange={(items) => update.mutate({ items })} />
              </aside>
            </div>
          )}
      </div>
    </div>
  );
}

function Title({ pull, canEdit, onSave }: { pull: PullDetail; canEdit: boolean; onSave: (title: string) => void }) {
  const [editing, setEditing] = useState(false);
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const title = String(new FormData(event.currentTarget).get("title")).trim();
    setEditing(false);
    if (title !== pull.title) onSave(title);
  }
  if (editing) {
    return (
      <form className="flex max-w-3xl gap-2" onSubmit={onSubmit}>
        {/* oxlint-disable-next-line jsx-a11y/no-autofocus -- it replaces the button that was just pressed */}
        <Input name="title" aria-label="Title" defaultValue={pull.title} required maxLength={200} autoFocus onKeyDown={(e) => e.key === "Escape" && setEditing(false)} />
        <Button type="submit">Save</Button><Button variant="ghost" onClick={() => setEditing(false)}>Cancel</Button>
      </form>
    );
  }
  return (
    <h1 className="group flex items-center gap-2 text-xl font-semibold break-words">
      <span>{pull.title} <span className="font-normal text-muted-foreground">!{pull.number}</span></span>
      {canEdit && <Button variant="ghost" size="icon-sm" aria-label="Change title" className="opacity-60 transition-opacity group-hover:opacity-100" onClick={() => setEditing(true)}><PencilIcon /></Button>}
    </h1>
  );
}

function Description({ pull, canEdit, onSave }: { pull: PullDetail; canEdit: boolean; onSave: (text: string) => void }) {
  const { path, project } = useProject();
  const [draft, setDraft] = useState<string | null>(null);
  if (draft !== null) {
    return (
      <form className="space-y-2" onSubmit={(e) => { e.preventDefault(); setDraft(null); onSave(draft); }}>
        <MentionBox rows={8} maxLength={20000} aria-label="Description" value={draft} people={project.members} onChange={setDraft} />
        <div className="flex gap-2"><Button type="submit" size="sm">Save description</Button><Button size="sm" variant="ghost" onClick={() => setDraft(null)}>Cancel</Button></div>
      </form>
    );
  }
  return (
    <section aria-label="Description" className="rounded-lg border bg-card p-4 shadow-xs">
      {pull.description ? <Markdown path={path} people={project.members}>{pull.description}</Markdown> : <p className="text-muted-foreground">No description.</p>}
      {canEdit && <Button variant="ghost" size="sm" className="mt-2 -ml-2.5" onClick={() => setDraft(pull.description)}><PencilIcon /> {pull.description ? "Edit" : "Describe it"}</Button>}
    </section>
  );
}

function MergeBox({ here, pull, canEdit, onChange }: { here: Here; pull: PullDetail; canEdit: boolean; onChange: (change: PullChange) => void }) {
  const client = useQueryClient();
  const repo = useRepo();
  const [removeBranch, setRemoveBranch] = useState(true);
  const [finish, setFinish] = useState(true);
  const merge = useMutation({
    mutationFn: (way: "merge" | "squash") => code.merge(here.path, here.repo, here.number, { head: pull.head, way, delete_source: removeBranch, finish_items: finish && pull.items.length > 0 }),
    onSuccess: (merged) => {
      client.setQueryData(pullKey(here), merged);
      toast.success(`Merged into ${merged.target}`);
    },
    onError: (error) => toast.error(error.message),
    onSettled: () => {
      refresh(client, here);
      for (const name of ["code", "items", "item"]) client.invalidateQueries({ queryKey: [name, here.path] });
    },
  });
  if (pull.status !== "open") {
    return pull.status === "closed" && canEdit && pull.source_exists && pull.target_exists
      ? <div className="flex items-center justify-between gap-3 rounded-lg border p-4">Closed without merging. <Button variant="outline" onClick={() => onChange({ status: "open" })}>Open again</Button></div>
      : null;
  }
  const missing = !pull.source_exists || !pull.target_exists;
  const ready = !missing && pull.conflicts.length === 0 && pull.checks.every((c) => c.ok);
  return (
    <section aria-label="Merging" className="space-y-3 rounded-lg border p-4">
      {missing && <p>The branch {pull.source_exists ? pull.target : pull.source} was deleted, so this can't be merged.</p>}
      {pull.conflicts.length > 0 && <Conflicts files={pull.conflicts} target={pull.target} />}
      <ul className="space-y-1.5 empty:hidden">
        {pull.checks.map((check) => (
          <li key={check.label.replace(/^\d+/, "")} className="flex items-center gap-2">
            {check.ok ? <CheckCircle2Icon className="size-4 animate-in text-emerald-600 zoom-in-50" aria-label="Done" /> : <CircleDashedIcon className="size-4 text-amber-600" aria-label="Not yet" />} {check.label}
          </li>
        ))}
      </ul>
      {ready && pull.checks.length === 0 && <p className="flex items-center gap-2"><CheckCircle2Icon className="size-4 text-emerald-600" aria-hidden="true" /> No conflicts with {pull.target}</p>}
      {canEdit && (
        <>
          <div className="flex flex-wrap gap-x-5 gap-y-2">
            {pull.source !== repo.default_branch && <Tick checked={removeBranch} onChange={setRemoveBranch}>Delete {pull.source} afterwards</Tick>}
            {pull.items.length > 0 && <Tick checked={finish} onChange={setFinish}>Finish {pull.items.length === 1 ? "the linked item" : "linked items"}</Tick>}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {pull.draft ? <Button onClick={() => onChange({ draft: false })}>Ready for review</Button> : (
              <span className="flex">
                <Button className="rounded-r-none" disabled={!ready} pending={merge.isPending} onClick={() => merge.mutate("merge")}><GitMergeIcon /> Merge</Button>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild><Button size="icon" className="rounded-l-none border-l-white/30" disabled={!ready || merge.isPending} aria-label="Other ways to merge"><ChevronDownIcon /></Button></DropdownMenuTrigger>
                  <DropdownMenuContent align="start" className="w-72">
                    <DropdownMenuItem onSelect={() => merge.mutate("merge")}><span className="grid"><span className="font-medium">Merge</span><span className="text-muted-foreground">Keeps every commit</span></span></DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => merge.mutate("squash")}><span className="grid"><span className="font-medium">Squash</span><span className="text-muted-foreground">Turns everything into one commit</span></span></DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </span>
            )}
            {!pull.draft && <Button variant="ghost" onClick={() => onChange({ draft: true })}>Back to draft</Button>}
            <Button variant="ghost" className="ml-auto" onClick={() => onChange({ status: "closed" })}>Close without merging</Button>
          </div>
        </>
      )}
    </section>
  );
}

function Tick({ checked, onChange, children }: { checked: boolean; onChange: (on: boolean) => void; children: ReactNode }) {
  return <label className="flex min-w-0 items-center gap-2 break-all"><input type="checkbox" className="size-4 shrink-0 accent-primary" checked={checked} onChange={(e) => onChange(e.target.checked)} /> <span>{children}</span></label>;
}

function LinkedItems({ pull, canEdit, onChange }: { pull: PullDetail; canEdit: boolean; onChange: (items: number[]) => void }) {
  const { path, project } = useProject();
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const field = event.currentTarget.elements.namedItem("item") as HTMLInputElement;
    const number = Number(field.value.split("-").at(-1));
    field.value = "";
    if (!pull.items.includes(number)) onChange([...pull.items, number]);
  }
  return (
    <section className="space-y-2">
      <h2 className="font-medium">Work items</h2>
      <ul className="flex flex-wrap gap-1.5 empty:hidden">
        {pull.items.map((number) => (
          <li key={number} className="flex animate-in items-center rounded-full border pl-2.5 text-xs duration-150 zoom-in-95">
            <ItemLink number={number} className="font-medium hover:underline">{itemName(path, number)}</ItemLink>
            {canEdit ? <Button variant="ghost" size="icon-xs" aria-label={`Unlink ${itemName(path, number)}`} onClick={() => onChange(pull.items.filter((n) => n !== number))}>×</Button> : <span className="py-1 pl-2.5" />}
          </li>
        ))}
      </ul>
      {canEdit && (
        <form className="flex gap-1.5" onSubmit={onSubmit}>
          <Input name="item" required aria-label="Work item to link" placeholder={`${project.key}-12`} pattern="([A-Za-z0-9]+-)?[0-9]+" title={`A number, such as ${project.key}-12`} autoComplete="off" />
          <Button type="submit" variant="outline">Link</Button>
        </form>
      )}
      {!canEdit && pull.items.length === 0 && <p className="text-muted-foreground">None linked.</p>}
    </section>
  );
}

function CommitsView({ here }: { here: Here }) {
  const query = useQuery({ queryKey: [...pullKey(here), "commits"], queryFn: () => code.pullCommits(here.path, here.repo, here.number) });
  if (query.isPending) return <ListSkeletons round />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  return query.data.length ? <CommitList commits={query.data} base="../../commits" /> : <Empty>No commits.</Empty>;
}

const same = (a: Place, b: Place) => a.path === b.path && a.old === b.old && a.line === b.line && a.text === b.text;

function FilesView({ here, changes, error, threads, canComment }: { here: Here; changes: Changes | undefined; error: Error | null; threads: Thread[]; canComment: boolean }) {
  const [writing, setWriting] = useState<Place | null>(null);
  if (!changes) return error ? <ErrorText>{error.message}</ErrorText> : <LineSkeletons count={8} />;
  return (
    <Diff
      files={changes.files} cut={changes.cut}
      annotations={{
        onComment: canComment ? setWriting : undefined,
        below: (place) => {
          const placed = threads.filter((t) => t.root.place && same(t.root.place, place));
          const open = writing && same(writing, place);
          if (!placed.length && !open) return null;
          return (
            <div className="space-y-3">
              <Threads here={here} threads={placed} canComment={canComment} />
              {open && <CommentForm here={here} place={place} label="Add comment" onDone={() => setWriting(null)} />}
            </div>
          );
        },
      }}
    />
  );
}

/** `changes` is given where the code itself is not on screen, to show the line instead. */
function Threads({ here, threads, canComment, changes }: { here: Here; threads: Thread[]; canComment: boolean; changes?: Changes }) {
  const list = useGlide<HTMLUListElement>();
  return (
    <ul ref={list} className="space-y-4 empty:hidden">
      {threads.map((thread) => <li key={stableKey(thread.root.id)}><OneThread here={here} thread={thread} canComment={canComment} changes={changes} showPlace={changes !== undefined} /></li>)}
    </ul>
  );
}

function OneThread({ here, thread: { root, answers }, canComment, changes, showPlace }: { here: Here; thread: Thread; canComment: boolean; changes?: Changes; showPlace: boolean }) {
  const client = useQueryClient();
  const queryKey = commentsKey(here);
  const [answering, setAnswering] = useState(false);
  const [open, setOpen] = useState(false);
  const resolve = useMutation({
    mutationFn: (resolved: boolean) => code.resolve(here.path, here.repo, here.number, root.id, resolved),
    onMutate: (resolved) => changeNow<PullComment[]>(client, queryKey, (all) => all.map((c) => (c.id === root.id ? { ...c, resolved } : c))),
    onError: (error, _resolved, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => refresh(client, here),
  });
  const { place } = root;
  const folded = root.resolved && !open;
  return (
    <article className={cn("space-y-3", place && "rounded-lg border bg-card p-3 shadow-xs")}>
      {place && (showPlace || root.resolved) && (
        <div className="flex items-center gap-2 text-xs text-muted-foreground">
          {root.resolved && <span className="flex items-center gap-1 text-emerald-700"><CheckCircle2Icon className="size-3.5" /> Resolved</span>}
          {showPlace && <Link to="?tab=files" className="min-w-0 truncate font-mono hover:underline">{place.path}:{place.line}</Link>}
          {showPlace && changes && !isCurrent(place, changes.files) && <span className="shrink-0">the line has changed since</span>}
          {root.resolved && <Button variant="ghost" size="xs" className="ml-auto" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? "Hide" : "Show"}</Button>}
        </div>
      )}
      {!folded && (
        <>
          {place && showPlace && <pre className="overflow-x-auto rounded-md bg-muted/60 px-3 py-1.5 font-mono text-xs">{place.text || " "}</pre>}
          <Comment here={here} comment={root} canDelete={answers.length === 0} />
          {answers.length > 0 && <div className="space-y-3 border-l-2 pl-3">{answers.map((c) => <Comment key={stableKey(c.id)} here={here} comment={c} canDelete />)}</div>}
          {canComment && !isPending(root.id) && (answering
            ? <CommentForm here={here} parent={root.id} label="Answer" onDone={() => setAnswering(false)} />
            : (
              <div className="flex gap-1.5">
                <Button variant="ghost" size="sm" onClick={() => setAnswering(true)}>Answer</Button>
                {place && <Button variant="ghost" size="sm" onClick={() => { setOpen(false); resolve.mutate(!root.resolved); }}>{root.resolved ? "Open again" : "Resolve"}</Button>}
              </div>
            ))}
        </>
      )}
    </article>
  );
}

function Comment({ here, comment, canDelete }: { here: Here; comment: PullComment; canDelete: boolean }) {
  const { me, project, path } = useProject();
  const client = useQueryClient();
  const queryKey = commentsKey(here);
  const remove = useMutation({
    mutationFn: () => code.deletePullComment(here.path, here.repo, here.number, comment.id),
    onMutate: () => changeNow<PullComment[]>(client, queryKey, (all) => all.filter((c) => c.id !== comment.id)),
    onError: (error, _none, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => refresh(client, here),
  });
  const mine = comment.author_id === me.id || project.role === "admin";
  return (
    <div className={cn("group/comment flex gap-2.5 transition-opacity", isPending(comment.id) && "opacity-60")}>
      <Person person={project.members.find((m) => m.id === comment.author_id) ?? { name: comment.author_name, photo: null }} />
      <div className="min-w-0 flex-1">
        <div className="flex min-h-6 items-center gap-2">
          <span className="font-medium">{comment.author_name}</span>
          <time className="text-muted-foreground" dateTime={comment.created_at} title={formatMoment(comment.created_at)}>{formatAgo(comment.created_at)}</time>
          {mine && canDelete && !isPending(comment.id) && (
            <span className="ml-auto opacity-0 transition-opacity group-hover/comment:opacity-100 focus-within:opacity-100">
              <ConfirmButton label="Delete" title="Delete this comment?" action="Delete comment" description="It is deleted for everyone. This can't be undone." onConfirm={() => remove.mutate()} />
            </span>
          )}
        </div>
        <Markdown path={path} people={project.members.filter((m) => comment.mentions.includes(m.id))}>{comment.body}</Markdown>
      </div>
    </div>
  );
}

function CommentForm({ here, label, parent, place, onDone }: { here: Here; label: string; parent?: string; place?: Place; onDone?: () => void }) {
  const { me, project } = useProject();
  const client = useQueryClient();
  const queryKey = commentsKey(here);
  const [body, setBody] = useState("");
  const add = useMutation({
    mutationFn: (comment: { body: string; mentions: string[] }) => code.addPullComment(here.path, here.repo, here.number, { ...comment, parent, place }),
    onMutate: async ({ body: text, mentions }) => {
      const id = pendingId();
      const comment: PullComment = { id, parent: parent ?? null, author_id: me.id, author_name: me.name, body: text, mentions, place: place ?? null, resolved: false, created_at: new Date().toISOString() };
      await changeNow<PullComment[]>(client, queryKey, (all) => [...all, comment]);
      return { id };
    },
    onSuccess: (comment, _body, { id }) => {
      settle(comment.id, id);
      client.setQueryData<PullComment[]>(queryKey, (all) => all?.map((c) => (c.id === id ? comment : c)));
    },
    onError: (error, { body: text }, context) => {
      // The form may be gone by now, so the text comes back in the message.
      toast.error(error.message, { description: onDone ? `Your comment: ${text}` : undefined, duration: 15_000 });
      setBody((typed) => typed || text);
      client.setQueryData<PullComment[]>(queryKey, (all) => all?.filter((c) => c.id !== context?.id));
    },
    onSettled: () => refresh(client, here),
  });
  function send() {
    const text = body.trim();
    if (!text) return;
    setBody("");
    add.mutate({ body: text, mentions: mentionedIn(text, project.members) });
    onDone?.();
  }
  return (
    <form className="grid animate-in gap-2 duration-150 fade-in-0" onSubmit={(e) => { e.preventDefault(); send(); }}>
      {/* oxlint-disable-next-line jsx-a11y/no-autofocus -- it opens because someone asked to write */}
      <MentionBox rows={3} maxLength={10000} aria-label={label} autoFocus={!!onDone} placeholder="Type @ to mention someone. Markdown works here." value={body} people={project.members} onChange={setBody} onSubmit={send} />
      <div className="flex gap-2">
        <Button type="submit" size="sm" variant="outline" disabled={!body.trim()}>{label}</Button>
        {onDone && <Button size="sm" variant="ghost" onClick={onDone}>Cancel</Button>}
      </div>
    </form>
  );
}
