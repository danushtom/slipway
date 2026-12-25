import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useParams, useSearchParams, Link } from "react-router";
import { XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { Commit } from "../../code";
import { code, shortSha } from "../../code";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { Diff } from "../../Diff";
import { useTitle } from "../../hooks";
import { ListSkeletons, LoadMore } from "../../loading";
import { Markdown } from "../../Markdown";
import { CommitRun } from "../../RunStatus";
import { Empty, ErrorText, Person } from "../../ui";
import { GettingStarted, useRepo, useVersions } from "./CodeShell";
import { VersionSelect, authorOf, spotLink } from "./Files";

const day = new Intl.DateTimeFormat(undefined, { dateStyle: "full" });

/** Commits in the order given, with a heading for each day. */
export function CommitList({ commits, base }: { commits: Commit[]; base: string }) {
  const { project } = useProject();
  const days = new Map<string, Commit[]>();
  for (const commit of commits) {
    const name = day.format(new Date(commit.at));
    days.set(name, [...(days.get(name) ?? []), commit]);
  }
  return (
    <div className="space-y-5">
      {[...days].map(([name, all]) => (
        <section key={name}>
          <h2 className="mb-2 font-medium text-muted-foreground">{name}</h2>
          <ul className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs">
            {all.map((commit) => (
              <li key={commit.sha} className="flex items-center gap-3 px-3 py-2.5 transition-colors hover:bg-muted/40">
                <Person person={authorOf(commit, project.members)} />
                <span className="grid min-w-0 flex-1">
                  <Link to={`${base}/${commit.sha}`} relative="path" className="truncate font-medium hover:underline">{commit.subject || "(no message)"}</Link>
                  <span className="truncate text-xs text-muted-foreground">{commit.author_name}, <time dateTime={commit.at} title={formatMoment(commit.at)}>{formatAgo(commit.at)}</time>{commit.parents.length > 1 && ", joins two branches"}</span>
                </span>
                <code className="shrink-0 rounded-md bg-muted px-1.5 py-0.5 text-xs">{shortSha(commit.sha)}</code>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

export function Commits() {
  const { path } = useProject();
  const repo = useRepo();
  const versions = useVersions(repo.name);
  const [params, setParams] = useSearchParams();
  const version = params.get("version") ?? repo.default_branch;
  const file = params.get("path") ?? "";
  const query = useInfiniteQuery({
    queryKey: ["code", path, repo.name, "commits", version, file],
    queryFn: ({ pageParam }) => code.commits(path, repo.name, { version, path: file }, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next,
    enabled: versions.data?.branches.length !== 0,
  });
  useTitle("Commits", repo.name);
  if (versions.data?.branches.length === 0) return <GettingStarted repo={repo} />;
  const set = (name: string, value: string) => setParams((current) => { if (value) current.set(name, value); else current.delete(name); return current; });
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <VersionSelect value={version} onChange={(value) => set("version", value)} />
        {file && <Button variant="secondary" onClick={() => set("path", "")}>Only {file} <XIcon aria-label="Show all commits" /></Button>}
      </div>
      {query.isPending && <ListSkeletons round />}
      {query.isError && !query.data && <ErrorText>{query.error.message}</ErrorText>}
      {query.data?.pages[0]?.items.length === 0 && <Empty>No commits here.</Empty>}
      {query.data && <CommitList commits={query.data.pages.flatMap((p) => p.items)} base="." />}
      <LoadMore query={query} skeleton={<ListSkeletons round count={2} />} />
    </div>
  );
}

export function CommitPage() {
  const { path, project } = useProject();
  const repo = useRepo();
  const { sha = "" } = useParams();
  const query = useQuery({ queryKey: ["code", path, repo.name, "commit", sha], queryFn: () => code.commit(path, repo.name, sha), staleTime: Infinity });
  useTitle(query.data?.subject ?? "Commit", repo.name);
  if (query.isPending) return <ListSkeletons />;
  if (!query.data) return <ErrorText>{query.error.message}</ErrorText>;
  const commit = query.data;
  return (
    <div className="space-y-5">
      <header className="space-y-3 rounded-lg border bg-card p-4 shadow-xs">
        <h1 className="text-lg font-semibold break-words">{commit.subject}</h1>
        {commit.body && <Markdown path={path} people={project.members}>{commit.body}</Markdown>}
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2 text-muted-foreground">
          <span className="flex items-center gap-2"><Person person={authorOf(commit, project.members)} size="xs" /> <span className="font-medium text-foreground">{commit.author_name}</span> {formatMoment(commit.at)}</span>
          <span>Commit <code>{shortSha(commit.sha)}</code></span>
          <CommitRun path={path} repo={repo.name} sha={commit.sha} />
          {commit.parents.map((parent) => <span key={parent}>Follows <Link to={`../${parent}`} relative="path" className="text-primary hover:underline"><code>{shortSha(parent)}</code></Link></span>)}
          <Link to={`../../files${spotLink({ version: commit.sha })}`} relative="path" className="text-primary hover:underline">Files at this point</Link>
        </div>
      </header>
      <Diff files={commit.files} cut={commit.cut} />
    </div>
  );
}
