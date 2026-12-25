import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { GitBranchIcon, GitPullRequestIcon, PlayIcon, WorkflowIcon } from "lucide-react";
import { useState } from "react";
import type { FormEvent } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { shortSha } from "../../code";
import type { Repo } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { useTitle } from "../../hooks";
import { ListSkeletons, LoadMore } from "../../loading";
import { runs } from "../../runs";
import type { Run } from "../../runs";
import { RunIcon, Took, statusLabel } from "../../RunStatus";
import { SearchSelect } from "../../SearchSelect";
import { Empty, ErrorText, Field, Modal, useCloseModal } from "../../ui";
import { useRepos } from "../../useRepos";

const STATUSES = ["running", "queued", "approval", "passed", "failed", "canceled"] as const;

const EXAMPLE = `# .slipway.yml
jobs:
  test:
    image: node:24
    steps:
      - npm ci
      - npm test`;

const WHY = { push: "push", pull: "pull request", manual: "started" };

export function Runs() {
  const { path, project, canEdit } = useProject();
  const repos = useRepos();
  const [params, setParams] = useSearchParams();
  const [starting, setStarting] = useState(false);
  const filters = { repo: params.get("repo") ?? "", branch: params.get("branch") ?? "", status: params.get("status") ?? "" };
  const active = Object.values(filters).some(Boolean);
  const query = useInfiniteQuery({
    queryKey: ["runs", path, filters],
    queryFn: ({ pageParam }) => runs.list(path, filters, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
  });
  useTitle("Pipelines", project.name);
  const set = (name: string, value: string) => setParams((current) => { if (value) current.set(name, value); else current.delete(name); return current; }, { replace: true });
  const all = query.data?.pages.flatMap((p) => p.items) ?? [];
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <SearchSelect label="Repository" value={filters.repo} onChange={(value) => set("repo", value)} options={[{ value: "", label: "All repositories" }, ...(repos.data ?? []).map((r) => ({ value: r.name, label: r.name }))]} />
        <SearchSelect label="Status" value={filters.status} onChange={(value) => set("status", value)} options={[{ value: "", label: "Any status" }, ...STATUSES.map((s) => ({ value: s, label: statusLabel(s), icon: <RunIcon status={s} /> }))]} />
        {filters.branch && <Button variant="secondary" onClick={() => set("branch", "")}><GitBranchIcon /> {filters.branch} ×</Button>}
        {canEdit && !!repos.data?.length && <Button className="ml-auto" onClick={() => setStarting(true)}><PlayIcon /> Run pipeline</Button>}
      </div>
      {query.isPending && <ListSkeletons />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data && all.length === 0 && (active ? <Empty>No runs match.</Empty> : (
        <Empty>
          <span className="grid justify-items-center gap-3">
            <WorkflowIcon className="size-8 text-muted-foreground/60" />
            <span>Test and deliver code by itself. Add a file like this to a repository, and it runs with every push.</span>
            <pre className="rounded-lg border bg-muted/50 p-3 text-left font-mono text-xs leading-5 text-foreground">{EXAMPLE}</pre>
            <span>Jobs are carried out by runners, which an admin sets up in the organisation's settings.</span>
          </span>
        </Empty>
      ))}
      <ul className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
        {all.map((run) => <Row key={run.number} run={run} onBranch={(branch) => set("branch", branch)} />)}
      </ul>
      <LoadMore query={query} skeleton={<ListSkeletons count={2} />} />
      {starting && repos.data && <Modal title="Run pipeline" onClose={() => setStarting(false)}><StartForm repos={repos.data} /></Modal>}
    </div>
  );
}

function Row({ run, onBranch }: { run: Run; onBranch: (branch: string) => void }) {
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5 transition-colors hover:bg-muted/40">
      <RunIcon status={run.status} className="size-5" />
      <span className="grid min-w-56 flex-1">
        <Link to={String(run.number)} className="truncate font-medium hover:underline">{run.title || run.name}</Link>
        <span className="truncate text-xs text-muted-foreground">{run.name} #{run.number}, {WHY[run.trigger]} by {run.started_by_name}</span>
      </span>
      <span className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground">
        <span className="truncate">{run.repo}</span>
        <button type="button" title={`Only ${run.branch}`} onClick={() => onBranch(run.branch)} className="flex max-w-48 items-center gap-1 rounded-md bg-muted px-1.5 py-0.5 font-mono transition-colors hover:bg-border">
          {run.pull ? <GitPullRequestIcon className="size-3 shrink-0" /> : <GitBranchIcon className="size-3 shrink-0" />}<span className="truncate">{run.branch}</span>
        </button>
        <code>{shortSha(run.sha)}</code>
      </span>
      <span className="grid w-24 text-right text-xs text-muted-foreground">
        <time dateTime={run.created_at} title={formatMoment(run.created_at)}>{formatAgo(run.created_at)}</time>
        <Took from={run.created_at} to={run.finished_at ?? (run.error ? run.created_at : null)} />
      </span>
    </li>
  );
}

function StartForm({ repos }: { repos: Repo[] }) {
  const { path } = useProject();
  const client = useQueryClient();
  const navigate = useNavigate();
  const close = useCloseModal();
  const [name, setName] = useState(repos[0]!.name);
  const repo = repos.find((r) => r.name === name) ?? repos[0]!;
  const start = useMutation({
    mutationFn: (branch: string) => runs.start(path, { repo: repo.name, branch }),
    onSuccess: (run) => {
      client.invalidateQueries({ queryKey: ["runs", path] });
      close();
      navigate(`/o/${path.replace("/", "/p/")}/pipelines/${run.number}`);
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    start.mutate(String(new FormData(event.currentTarget).get("branch")).trim());
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Repository"><SearchSelect label="Repository" value={repo.name} onChange={setName} options={repos.map((r) => ({ value: r.name, label: r.name }))} /></Field>
      <Field label="Branch"><Input key={repo.name} name="branch" required defaultValue={repo.default_branch} className="font-mono text-xs" spellCheck={false} /></Field>
      {start.isError && <ErrorText>{start.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={start.isPending}>Run</Button>
    </form>
  );
}
