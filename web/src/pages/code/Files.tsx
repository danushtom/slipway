import { useQuery } from "@tanstack/react-query";
import { BookOpenIcon, CornerLeftUpIcon, DownloadIcon, FileCode2Icon, FileCogIcon, FileIcon, FileImageIcon, FileTextIcon, FolderIcon, GitBranchIcon, HistoryIcon, LinkIcon, TagIcon } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Fragment } from "react";
import { Link, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import { ApiError } from "../../api";
import type { User } from "../../api";
import { code, rawUrl, shortSha } from "../../code";
import type { Commit, Entry } from "../../code";
import { CodeText, languageOf } from "../../CodeText";
import { useProject } from "../../data";
import { formatAgo, formatMoment } from "../../dates";
import { LineSkeletons, ListSkeletons } from "../../loading";
import { Markdown } from "../../Markdown";
import { SearchSelect } from "../../SearchSelect";
import { formatSize } from "../../sizes";
import { Empty, ErrorText, Person } from "../../ui";
import { GettingStarted, useRepo, useVersions } from "./CodeShell";

/** Where one is: `version` is a branch, tag or commit; either `folder` or `file` is open. */
export function useSpot() {
  const repo = useRepo();
  const [params] = useSearchParams();
  return { version: params.get("version") ?? repo.default_branch, folder: params.get("folder") ?? "", file: params.get("file") };
}

export function spotLink(values: { version?: string; folder?: string; file?: string; path?: string }) {
  const params = new URLSearchParams();
  for (const [name, value] of Object.entries(values)) if (value) params.set(name, value);
  return `?${params}`;
}

export function VersionSelect({ value, onChange, tags = true, label = "Branch or tag" }: { value: string; onChange: (value: string) => void; tags?: boolean; label?: string }) {
  const versions = useVersions(useRepo().name).data;
  const icon = <GitBranchIcon className="text-muted-foreground" />;
  const options = [
    ...(versions?.branches ?? []).map((b) => ({ value: b.name, label: b.name, icon })),
    ...(tags ? (versions?.tags ?? []).map((t) => ({ value: t.name, label: t.name, icon: <TagIcon className="text-muted-foreground" /> })) : []),
  ];
  return <SearchSelect label={label} growing className="max-w-64" value={value} selected={{ value, label: /^[0-9a-f]{40}$/.test(value) ? shortSha(value) : value || "Choose", icon }} options={options} onChange={onChange} />;
}

export function Files() {
  const repo = useRepo();
  const versions = useVersions(repo.name);
  const [, setParams] = useSearchParams();
  const { version, folder, file } = useSpot();
  if (versions.isPending) return <ListSkeletons />;
  if (versions.data?.branches.length === 0) return <GettingStarted repo={repo} />;
  const path = file ?? folder;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <VersionSelect value={version} onChange={(next) => setParams((current) => { current.set("version", next); return current; })} />
        <Crumbs repo={repo.name} version={version} path={path} />
        <Button asChild variant="ghost" size="sm" className="ml-auto"><Link to={`../commits${spotLink({ version, path })}`} relative="path"><HistoryIcon /> History</Link></Button>
      </div>
      {file === null ? <FolderView version={version} folder={folder} /> : <OneFile version={version} file={file} />}
    </div>
  );
}

function Crumbs({ repo, version, path }: { repo: string; version: string; path: string }) {
  const parts = path ? path.split("/") : [];
  return (
    <nav aria-label="Folder" className="flex min-w-0 flex-wrap items-center gap-1.5 break-all">
      {parts.length ? <Link to={spotLink({ version })} className="font-medium text-primary hover:underline">{repo}</Link> : <span className="font-medium">{repo}</span>}
      {parts.map((part, i) => (
        <Fragment key={i}>
          <span className="text-muted-foreground" aria-hidden="true">/</span>
          {i === parts.length - 1 ? <span className="font-medium">{part}</span> : <Link to={spotLink({ version, folder: parts.slice(0, i + 1).join("/") })} className="text-primary hover:underline">{part}</Link>}
        </Fragment>
      ))}
    </nav>
  );
}

/** The person behind a commit, by e-mail address. Git knows people by nothing else. */
export function authorOf(commit: Commit, people: User[]) {
  const email = commit.author_email.toLowerCase();
  return people.find((p) => p.email.toLowerCase() === email) ?? { name: commit.author_name, photo: null };
}

function LastCommit({ commit }: { commit: Commit | null }) {
  const { project } = useProject();
  if (!commit) return null;
  return (
    <div className="flex items-center gap-2 border-b bg-muted/40 px-3 py-2">
      <Person person={authorOf(commit, project.members)} size="xs" />
      <span className="shrink-0 font-medium max-sm:sr-only">{commit.author_name}</span>
      <Link to={`../commits/${commit.sha}`} relative="path" className="min-w-0 flex-1 truncate text-muted-foreground hover:text-foreground hover:underline">{commit.subject}</Link>
      <time dateTime={commit.at} title={formatMoment(commit.at)} className="shrink-0 text-muted-foreground">{formatAgo(commit.at)}</time>
    </div>
  );
}

function iconFor({ name, kind }: Entry): [LucideIcon, string] {
  if (kind === "folder") return [FolderIcon, "fill-primary/15 text-primary"];
  if (kind === "link" || kind === "module") return [LinkIcon, "text-muted-foreground"];
  if (/\.(png|jpe?g|gif|webp|svg|ico)$/i.test(name)) return [FileImageIcon, "text-violet-600"];
  if (/\.(md|txt|rst|adoc)$/i.test(name) || /^(license|readme)/i.test(name)) return [FileTextIcon, "text-sky-600"];
  if (/^\.|\.(json|ya?ml|toml|ini|lock|cfg|conf)$|^dockerfile/i.test(name)) return [FileCogIcon, "text-amber-600"];
  return languageOf(name) ? [FileCode2Icon, "text-teal-600"] : [FileIcon, "text-muted-foreground"];
}

function Failed({ error }: { error: Error }) {
  return error instanceof ApiError && error.status === 404 ? <Empty>{error.message}</Empty> : <ErrorText>{error.message}</ErrorText>;
}

function FolderView({ version, folder }: { version: string; folder: string }) {
  const { path } = useProject();
  const repo = useRepo();
  const query = useQuery({ queryKey: ["code", path, repo.name, "tree", version, folder], queryFn: () => code.tree(path, repo.name, { version, path: folder }) });
  if (query.isPending) return <ListSkeletons count={8} />;
  if (!query.data) return <Failed error={query.error} />;
  const at = (name: string) => (folder ? `${folder}/${name}` : name);
  const readme = query.data.entries.find((e) => e.kind === "file" && /^readme\.(md|markdown)$/i.test(e.name));
  const row = "flex items-center gap-2.5 px-3 py-2 transition-colors hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none";
  return (
    <>
      <div className="overflow-hidden rounded-lg border bg-card shadow-xs">
        <LastCommit commit={query.data.last_commit} />
        <ul className="divide-y">
          {folder && <li><Link to={spotLink({ version, folder: folder.split("/").slice(0, -1).join("/") })} className={row}><CornerLeftUpIcon className="size-4 text-muted-foreground" aria-hidden="true" /> Up one folder</Link></li>}
          {query.data.entries.map((entry) => {
            const [Icon, color] = iconFor(entry);
            const inside = <><Icon className={`size-4 shrink-0 ${color}`} aria-hidden="true" /><span className="min-w-0 flex-1 truncate">{entry.name}</span>{entry.size !== null && <span className="text-xs text-muted-foreground tabular-nums">{formatSize(entry.size)}</span>}</>;
            return (
              <li key={entry.name}>
                {entry.kind === "module"
                  ? <span className={row} title="Another repository">{inside}</span>
                  : <Link to={spotLink({ version, [entry.kind === "folder" ? "folder" : "file"]: at(entry.name) })} className={row}>{inside}</Link>}
              </li>
            );
          })}
        </ul>
      </div>
      {readme && <Readme version={version} file={at(readme.name)} />}
    </>
  );
}

function useFile(version: string, file: string) {
  const { path } = useProject();
  const repo = useRepo();
  return useQuery({ queryKey: ["code", path, repo.name, "file", version, file], queryFn: () => code.file(path, repo.name, { version, path: file }) });
}

/** Follows a link in a file the way it would work inside the repository. */
export function follow(from: string, target: string) {
  const [place = ""] = target.split(/[?#]/);
  const parts = from.split("/").slice(0, -1);
  for (const part of decodeURIComponent(place).split("/")) {
    if (part === "..") parts.pop();
    else if (part && part !== ".") parts.push(part);
  }
  return parts.join("/");
}

function Rendered({ version, file, text }: { version: string; file: string; text: string }) {
  const { path } = useProject();
  const repo = useRepo();
  const resolve = (target: string, isImage: boolean) => {
    const to = follow(file, target);
    return isImage ? rawUrl(path, repo.name, { version, path: to }) : spotLink({ version, file: to });
  };
  return <Markdown path={path} resolve={resolve} className="max-w-4xl p-5">{text}</Markdown>;
}

function Readme({ version, file }: { version: string; file: string }) {
  const query = useFile(version, file);
  if (query.isPending) return <LineSkeletons />;
  if (!query.data?.text) return null;
  return (
    <section aria-label={file} className="rounded-lg border bg-card shadow-xs">
      <h2 className="flex items-center gap-2 border-b px-3 py-2 font-medium"><BookOpenIcon className="size-4 text-muted-foreground" aria-hidden="true" /> {file.split("/").at(-1)}</h2>
      <Rendered version={version} file={file} text={query.data.text} />
    </section>
  );
}

function OneFile({ version, file }: { version: string; file: string }) {
  const { path } = useProject();
  const repo = useRepo();
  const [params, setParams] = useSearchParams();
  const query = useFile(version, file);
  if (query.isPending) return <ListSkeletons count={6} />;
  if (!query.data) return <Failed error={query.error} />;
  const { size, text, is_image, last_commit } = query.data;
  const url = rawUrl(path, repo.name, { version, path: file });
  const isPage = /\.(md|markdown)$/i.test(file) && text !== null;
  const plain = params.has("plain");
  return (
    <div className="overflow-clip rounded-lg border bg-card shadow-xs">
      <LastCommit commit={last_commit} />
      <div className="flex items-center gap-2 border-b px-3 py-1.5">
        <span className="flex-1 text-xs text-muted-foreground">{text !== null && `${text.replace(/\n$/, "").split("\n").length.toLocaleString()} lines, `}{formatSize(size)}</span>
        {isPage && <Button variant="ghost" size="sm" onClick={() => setParams((current) => { if (plain) current.delete("plain"); else current.set("plain", "1"); return current; }, { replace: true })}>{plain ? "Show as page" : "Show as text"}</Button>}
        <Button asChild variant="ghost" size="sm"><a href={url} download={file.split("/").at(-1)}><DownloadIcon /> Download</a></Button>
      </div>
      {is_image ? <div className="grid place-items-center bg-muted/30 p-6"><img src={url} alt={file} className="max-h-[70dvh] max-w-full" /></div>
        : text === null ? <p className="p-8 text-center text-muted-foreground">This file can't be shown here. Download it to look at it.</p>
        : isPage && !plain ? <Rendered version={version} file={file} text={text} />
        : text === "" ? <p className="p-8 text-center text-muted-foreground">This file is empty.</p>
        : <CodeText text={text} name={file} />}
    </div>
  );
}
