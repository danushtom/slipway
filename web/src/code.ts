import { query, projectAt, request } from "./api";
import type { Page, ProjectPath } from "./api";

export interface BranchRule {
  /** A branch, or all in a folder, such as "release/*". */
  branch: string;
  approvals: number;
  needs_item: boolean;
  needs_resolved: boolean;
  reset_on_push: boolean;
  /** The pipeline has to pass. */
  needs_run: boolean;
}

export interface Repo {
  name: string;
  description: string;
  default_branch: string;
  size: number;
  rules: BranchRule[];
  created_at: string;
}

export interface Ref {
  name: string;
  sha: string;
  updated_at: string;
  subject: string;
}

export interface Branch extends Ref {
  ahead: number;
  behind: number;
  protected: boolean;
}

export interface Versions {
  branches: Branch[];
  tags: Ref[];
}

export interface Commit {
  sha: string;
  parents: string[];
  author_name: string;
  author_email: string;
  at: string;
  subject: string;
  body: string;
}

export interface Entry {
  name: string;
  kind: "folder" | "file" | "link" | "module";
  size: number | null;
}

export interface Folder {
  sha: string;
  entries: Entry[];
  last_commit: Commit | null;
}

export interface FileView {
  sha: string;
  size: number;
  /** Nothing for pictures, other binary files and very large ones. */
  text: string | null;
  is_image: boolean;
  last_commit: Commit | null;
}

export interface FileDiff {
  path: string;
  old_path: string | null;
  status: "added" | "deleted" | "renamed" | "changed";
  binary: boolean;
  additions: number;
  deletions: number;
  hunks: { old_start: number; new_start: number; lines: string[] }[];
}

export interface Changes {
  files: FileDiff[];
  cut: boolean;
}

export type PullStatus = "open" | "merged" | "closed";
export type Vote = "approved" | "waiting";

export interface Pull {
  number: number;
  title: string;
  source: string;
  target: string;
  status: PullStatus;
  draft: boolean;
  author_id: string;
  author_name: string;
  reviewers: { user_id: string; vote: Vote | null }[];
  items: number[];
  comment_count: number;
  created_at: string;
  updated_at: string;
  closed_at: string | null;
  closed_by: string | null;
  merge_sha: string | null;
}

export interface PullDetail extends Pull {
  description: string;
  head: string;
  checks: { label: string; ok: boolean }[];
  conflicts: string[];
  source_exists: boolean;
  target_exists: boolean;
}

/** A line of code a comment is about. */
export interface Place {
  path: string;
  old: boolean;
  line: number;
  text: string;
}

export interface PullComment {
  id: string;
  parent: string | null;
  author_id: string;
  author_name: string;
  body: string;
  mentions: string[];
  place: Place | null;
  resolved: boolean;
  created_at: string;
}

export interface ItemCode {
  commits: { repo: string; sha: string; title: string; author: string; at: string }[];
  pulls: (Pick<Pull, "number" | "title" | "status"> & { repo: string })[];
}

export interface NewPull {
  title: string;
  description: string;
  mentions: string[];
  source: string;
  target: string;
  draft: boolean;
  reviewers: string[];
}

export type PullChange = Partial<Pick<PullDetail, "title" | "description" | "draft" | "items" | "status">> & { reviewers?: string[]; mentions?: string[] };

/** Where in a repository to look. */
export interface Spot {
  version?: string;
  path?: string;
}

const all = (path: ProjectPath) => `${projectAt(path)}/repos`;
const at = (path: ProjectPath, repo: string) => `${all(path)}/${encodeURIComponent(repo)}`;

export const code = {
  repos: (path: ProjectPath) => request<Repo[]>("GET", all(path)),
  createRepo: (path: ProjectPath, body: { name: string; description: string; readme: boolean }) => request<Repo>("POST", all(path), body),
  updateRepo: (path: ProjectPath, repo: string, body: Partial<Pick<Repo, "description" | "default_branch" | "rules">>) => request<Repo>("PATCH", at(path, repo), body),
  deleteRepo: (path: ProjectPath, repo: string) => request<void>("DELETE", at(path, repo)),
  versions: (path: ProjectPath, repo: string) => request<Versions>("GET", `${at(path, repo)}/versions`),
  tree: (path: ProjectPath, repo: string, spot: Spot) => request<Folder>("GET", `${at(path, repo)}/tree${query(spot)}`),
  file: (path: ProjectPath, repo: string, spot: Spot) => request<FileView>("GET", `${at(path, repo)}/file${query(spot)}`),
  commits: (path: ProjectPath, repo: string, spot: Spot, after: string | null) => request<Page<Commit>>("GET", `${at(path, repo)}/commits${query({ ...spot, after })}`),
  commit: (path: ProjectPath, repo: string, sha: string) => request<Commit & Changes>("GET", `${at(path, repo)}/commits/${encodeURIComponent(sha)}`),
  createBranch: (path: ProjectPath, repo: string, body: { name: string; from: string }) => request<void>("POST", `${at(path, repo)}/branches`, body),
  deleteBranch: (path: ProjectPath, repo: string, name: string) => request<void>("DELETE", `${at(path, repo)}/branches${query({ name })}`),
  compare: (path: ProjectPath, repo: string, source: string, target: string) =>
    request<Changes & { commits: Commit[]; conflicts: string[] }>("GET", `${at(path, repo)}/compare${query({ source, target })}`),

  pulls: (path: ProjectPath, repo: string, status: PullStatus, after: string | null) => request<Page<Pull>>("GET", `${at(path, repo)}/pulls${query({ status, after })}`),
  createPull: (path: ProjectPath, repo: string, body: NewPull) => request<PullDetail>("POST", `${at(path, repo)}/pulls`, body),
  pull: (path: ProjectPath, repo: string, number: number) => request<PullDetail>("GET", `${at(path, repo)}/pulls/${number}`),
  updatePull: (path: ProjectPath, repo: string, number: number, body: PullChange) => request<PullDetail>("PATCH", `${at(path, repo)}/pulls/${number}`, body),
  pullFiles: (path: ProjectPath, repo: string, number: number) => request<Changes & { head: string }>("GET", `${at(path, repo)}/pulls/${number}/files`),
  pullCommits: (path: ProjectPath, repo: string, number: number) => request<Commit[]>("GET", `${at(path, repo)}/pulls/${number}/commits`),
  vote: (path: ProjectPath, repo: string, number: number, vote: Vote | null) => request<PullDetail>("POST", `${at(path, repo)}/pulls/${number}/vote`, { vote }),
  merge: (path: ProjectPath, repo: string, number: number, body: { head: string; way: "merge" | "squash"; delete_source: boolean; finish_items: boolean }) =>
    request<PullDetail>("POST", `${at(path, repo)}/pulls/${number}/merge`, body),
  pullComments: (path: ProjectPath, repo: string, number: number) => request<PullComment[]>("GET", `${at(path, repo)}/pulls/${number}/comments`),
  addPullComment: (path: ProjectPath, repo: string, number: number, body: { body: string; mentions: string[]; parent?: string; place?: Place }) =>
    request<PullComment>("POST", `${at(path, repo)}/pulls/${number}/comments`, body),
  resolve: (path: ProjectPath, repo: string, number: number, id: string, resolved: boolean) =>
    request<void>("PATCH", `${at(path, repo)}/pulls/${number}/comments/${id}`, { resolved }),
  deletePullComment: (path: ProjectPath, repo: string, number: number, id: string) => request<void>("DELETE", `${at(path, repo)}/pulls/${number}/comments/${id}`),

  itemCode: (path: ProjectPath, number: number) => request<ItemCode>("GET", `${projectAt(path)}/items/${number}/code`),
};

export const rawUrl = (path: ProjectPath, repo: string, spot: Spot) => `/api${at(path, repo)}/raw${query(spot)}`;

/** The address to give to Git. */
export const cloneUrl = (path: ProjectPath, repo: string) => `${window.location.origin}/git/${path}/${repo}.git`;

export const shortSha = (sha: string) => sha.slice(0, 8);

/** A name for a branch about a work item, such as "web-12-fix-the-login". */
export function branchFor(key: string, number: number, title: string) {
  const words = title.normalize("NFKD").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
  return `${key.toLowerCase()}-${number}${words && `-${words.slice(0, 40).replace(/-+$/, "")}`}`;
}

export interface DiffLine {
  kind: " " | "+" | "-" | "\\";
  text: string;
  /** Line numbers in the two versions, where the line is in them. */
  old: number | null;
  new: number | null;
}

/** Works out the line numbers of a part of a diff. */
export function numbered({ old_start, new_start, lines }: FileDiff["hunks"][number]): DiffLine[] {
  let [before, after] = [old_start, new_start];
  return lines.map((line) => {
    const kind = (line[0] ?? " ") as DiffLine["kind"];
    return {
      kind,
      text: line.slice(1),
      old: kind === "+" ? null : before++,
      new: kind === "-" ? null : after++,
    };
  });
}

/** Comments that answer each other, the first one leading. */
export interface Thread {
  root: PullComment;
  answers: PullComment[];
}

export function threadsOf(comments: PullComment[]): Thread[] {
  const threads = new Map<string, Thread>();
  for (const comment of comments) {
    if (comment.parent) threads.get(comment.parent)?.answers.push(comment);
    else threads.set(comment.id, { root: comment, answers: [] });
  }
  return [...threads.values()];
}

/** Whether a comment's line is still in the files as it was. */
export function isCurrent(place: Place, files: FileDiff[]) {
  return files.some((file) =>
    file.path === place.path &&
    file.hunks.some((hunk) => numbered(hunk).some((line) => line[place.old ? "old" : "new"] === place.line && line.text === place.text)));
}
