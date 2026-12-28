import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckIcon, ChevronRightIcon, DownloadIcon, GitBranchIcon, GitPullRequestIcon, PackageIcon, RocketIcon, RotateCcwIcon, SquareIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { InWords } from "../../ai/InWords";
import { splitPath } from "../../api";
import type { ProjectPath } from "../../api";
import { shortSha } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { useTitle } from "../../hooks";
import { LineSkeletons, ListSkeletons } from "../../loading";
import { artifactUrl, isFinished, plainText, runs, stagesOf } from "../../runs";
import type { Job, LogPart, RunDetail } from "../../runs";
import { RunIcon, Took, statusLabel } from "../../RunStatus";
import { formatSize } from "../../sizes";
import { ErrorText } from "../../ui";

export function RunPage() {
  const { path, project, canEdit } = useProject();
  const number = Number(useParams().number);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [params, setParams] = useSearchParams();
  const queryKey = ["run", path, number];
  const query = useQuery({ queryKey, queryFn: () => runs.one(path, number) });
  const saved = (run: RunDetail) => {
    client.setQueryData(queryKey, run);
    client.invalidateQueries({ queryKey: ["runs", path] });
  };
  const failed = (error: Error) => { toast.error(error.message); client.invalidateQueries({ queryKey }); };
  const again = useMutation({ mutationFn: () => runs.again(path, number), onSuccess: (run) => navigate(`../${run.number}`, { relative: "path" }), onError: failed });
  const stop = useMutation({ mutationFn: () => runs.stop(path, number), onSuccess: saved, onError: failed });
  const decide = useMutation({ mutationFn: ({ job, approve }: { job: string; approve: boolean }) => runs.decide(path, number, job, approve), onSuccess: saved, onError: failed });
  useTitle(query.data ? `${query.data.name} #${number}` : "Run", project.name);
  if (query.isPending) return <ListSkeletons />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  const run = query.data;
  const code = `/o/${path.replace("/", "/p/")}/code/${run.repo}`;
  const busy = (job: Job) => job.status === "running" || job.status === "failed";
  const open = run.jobs.find((job) => job.key === params.get("job")) ?? run.jobs.find(busy) ?? run.jobs[0];
  return (
    <div className="space-y-5">
      <header className="flex flex-wrap items-start gap-3">
        <RunIcon status={run.status} className="mt-1 size-5" />
        <div className="min-w-60 flex-1 space-y-1">
          <h1 className="text-xl font-semibold break-words">{run.title || run.name} <span className="font-normal text-muted-foreground">#{run.number}</span></h1>
          <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-muted-foreground">
            <span>{statusLabel(run.status)}</span>
            <span>{run.name} in {run.repo}</span>
            {run.pull
              ? <Link to={`${code}/pulls/${run.pull}`} className="flex items-center gap-1 hover:underline"><GitPullRequestIcon className="size-3.5" /> Pull request {run.pull}</Link>
              : <Link to={`${code}/files?version=${encodeURIComponent(run.branch)}`} className="flex items-center gap-1 hover:underline"><GitBranchIcon className="size-3.5" /> {run.branch}</Link>}
            <Link to={`${code}/commits/${run.sha}`} className="hover:underline"><code>{shortSha(run.sha)}</code></Link>
            <time dateTime={run.created_at} title={formatMoment(run.created_at)}>{formatAgo(run.created_at)} by {run.started_by_name}</time>
            {!run.error && <Took from={run.created_at} to={run.finished_at} />}
          </p>
        </div>
        {canEdit && (isFinished(run.status)
          ? <Button variant="outline" pending={again.isPending} onClick={() => again.mutate()}><RotateCcwIcon /> Run again</Button>
          : <Button variant="outline" pending={stop.isPending} onClick={() => stop.mutate()}><SquareIcon className="fill-current" /> Stop</Button>)}
      </header>
      {run.error && <div className="rounded-lg border border-red-200 bg-red-50 p-3"><p className="font-medium">The pipeline file has a mistake</p><p className="font-mono text-xs break-words">{run.error}</p></div>}
      {run.jobs.length > 0 && <Stages jobs={run.jobs} open={open?.key} onOpen={(key) => setParams({ job: key }, { replace: true })} />}
      {run.jobs.filter((job) => job.status === "approval").map((job) => (
        <div key={job.key} className="flex animate-in flex-wrap items-center gap-3 rounded-lg border border-amber-200 bg-amber-50 p-3 fade-in-0">
          <RocketIcon className="size-4 text-amber-700" aria-hidden="true" />
          <p className="flex-1"><span className="font-medium">{job.key}</span> waits for approval to go to <span className="font-medium">{job.environment}</span>.</p>
          {job.can_approve && (
            <span className="flex gap-2">
              <Button variant="ghost" disabled={decide.isPending} onClick={() => decide.mutate({ job: job.key, approve: false })}>Refuse</Button>
              <Button pending={decide.isPending} onClick={() => decide.mutate({ job: job.key, approve: true })}><CheckIcon /> Approve</Button>
            </span>
          )}
        </div>
      ))}
      {run.jobs.some((job) => job.status === "failed") && <InWords org={splitPath(path).org} part="runs" kind="run" about={{ project: project.key, number, repo: run.repo, sha: run.sha, job: open?.status === "failed" ? open.key : "" }} title="Why it failed" hint="Reads the end of the log and the changes of this commit, and says what to try." action="Find out" />}
      {open && <OneJob key={open.key} path={path} run={number} job={open} />}
      {run.artifacts.length > 0 && (
        <section>
          <h2 className="mb-2 font-medium">Artifacts</h2>
          <ul className="divide-y rounded-lg border bg-card shadow-xs">
            {run.artifacts.map((artifact) => (
              <li key={artifact.id} className="flex items-center gap-3 px-3 py-2">
                <PackageIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="grid min-w-0 flex-1"><span className="truncate">{artifact.name}</span><span className="text-xs text-muted-foreground">{formatSize(artifact.size)}, from {artifact.job}{artifact.expires_at && `, kept until ${formatMoment(artifact.expires_at)}`}</span></span>
                <Button asChild variant="ghost" size="sm"><a href={artifactUrl(path, number, artifact.id)} download={artifact.name}><DownloadIcon /> Download</a></Button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}

/** Jobs from left to right in the order they can run. */
function Stages({ jobs, open, onOpen }: { jobs: Job[]; open?: string; onOpen: (key: string) => void }) {
  return (
    <nav aria-label="Jobs" className="flex items-center gap-2 overflow-x-auto p-1">
      {stagesOf(jobs).map((stage, i) => (
        <div key={i} className="contents">
          {i > 0 && <ChevronRightIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
          <div className="grid shrink-0 gap-2">
            {stage.map((job) => (
              <button
                key={job.key} type="button" aria-current={job.key === open} title={job.needs.length ? `After ${job.needs.join(", ")}` : undefined} onClick={() => onOpen(job.key)}
                className={cn("flex w-52 items-center gap-2.5 rounded-lg border bg-card px-3 py-2 text-left shadow-xs transition duration-150 outline-none hover:border-foreground/20 hover:shadow-sm focus-visible:ring-3 focus-visible:ring-ring/50 active:scale-98", job.key === open && "border-primary ring-1 ring-primary")}
              >
                <RunIcon status={job.status} />
                <span className="grid min-w-0 flex-1"><span className="truncate font-medium">{job.key}</span><span className="truncate text-xs text-muted-foreground">{job.environment ? `to ${job.environment}` : statusLabel(job.status)}</span></span>
                <span className="text-xs text-muted-foreground"><Took from={job.started_at} to={job.finished_at} /></span>
              </button>
            ))}
          </div>
        </div>
      ))}
    </nav>
  );
}

const POLL_MS = 1000;

/** The log of a job. Keeps asking for what is new until the job is over. */
function useLog(path: ProjectPath, run: number, job: Job) {
  const [parts, setParts] = useState<LogPart[]>([]);
  const [state, setState] = useState<{ loading: boolean; error: Error | null }>({ loading: true, error: null });
  const over = isFinished(job.status);
  const last = useRef<string | null>(null);
  useEffect(() => {
    const stop = new AbortController();
    async function follow() {
      while (!stop.signal.aborted) {
        try {
          const page = await runs.log(path, run, job.key, last.current, stop.signal);
          if (page.items.length) {
            last.current = page.items.at(-1)!.id;
            setParts((all) => [...all, ...page.items]);
          }
          setState({ loading: false, error: null });
          if (page.next) continue;
          if (over) return;
        } catch (error) {
          if (stop.signal.aborted) return;
          setState({ loading: false, error: error as Error });
        }
        await new Promise((resolve) => setTimeout(resolve, POLL_MS));
      }
    }
    follow();
    return () => stop.abort();
  }, [path, run, job.key, over]);
  return { parts, ...state };
}

function OneJob({ path, run, job }: { path: ProjectPath; run: number; job: Job }) {
  const { parts, loading, error } = useLog(path, run, job);
  const [chosen, setChosen] = useState<Record<number, boolean>>({});
  const waiting = ["waiting", "approval", "queued"].includes(job.status);
  return (
    <section aria-label={job.key} className="overflow-hidden rounded-lg border bg-card shadow-xs">
      <header className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b px-3 py-2.5">
        <h2 className="font-medium">{job.key}</h2>
        <span className="text-xs text-muted-foreground">{statusLabel(job.status)}{job.runner && ` on ${job.runner}`}{job.approved_by && `, decided by ${job.approved_by}`}</span>
        {job.error && <span className="w-full text-xs text-destructive">{job.error}</span>}
      </header>
      {error && <div className="p-3"><ErrorText>{error.message}</ErrorText></div>}
      {job.status === "queued" && <p className="p-4 text-muted-foreground">{job.waits_for ?? "Waiting for a runner to take it. If none does, check that one is connected in the organisation's settings."}</p>}
      {!waiting && (
        <ol className="divide-y">
          {job.steps.map((step, i) => {
            const text = plainText(parts.filter((p) => p.step === i).map((p) => p.text).join(""));
            const open = chosen[i] ?? (step.status === "running" || step.status === "failed" || job.steps.length === 1);
            return (
              <li key={i}>
                <button type="button" aria-expanded={open} onClick={() => setChosen({ ...chosen, [i]: !open })} className="flex w-full items-center gap-2 px-3 py-2 text-left transition-colors outline-none hover:bg-muted/50 focus-visible:bg-muted/50">
                  <ChevronRightIcon className={cn("size-3.5 text-muted-foreground transition-transform", open && "rotate-90")} aria-hidden="true" />
                  <RunIcon status={step.status} />
                  <span className="min-w-0 flex-1 truncate font-mono text-xs">{step.name}</span>
                  <span className="text-xs text-muted-foreground"><Took from={step.started_at} to={step.finished_at ?? (isFinished(job.status) ? job.finished_at : null)} /></span>
                </button>
                {open && (loading ? <div className="p-3"><LineSkeletons /></div> : <Log text={text} following={step.status === "running"} />)}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

/** Stays at the end while more is coming, unless someone scrolled up to read. */
function Log({ text, following }: { text: string; following: boolean }) {
  const box = useRef<HTMLPreElement>(null);
  const atEnd = useRef(true);
  useEffect(() => {
    if (following && atEnd.current) box.current?.scrollTo(0, box.current.scrollHeight);
  }, [text, following]);
  if (!text) return <p className="bg-neutral-950 px-4 py-3 font-mono text-xs text-neutral-400">{following ? "Nothing written yet" : "It wrote nothing"}</p>;
  return (
    // oxlint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- lets a keyboard scroll it
    <pre tabIndex={0}
      ref={box} aria-label="Log" className="max-h-[60dvh] overflow-auto bg-neutral-950 px-4 py-3 font-mono text-xs leading-5 break-words whitespace-pre-wrap text-neutral-100 outline-none"
      onScroll={(e) => { const el = e.currentTarget; atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 30; }}
    >
      {text}
    </pre>
  );
}
