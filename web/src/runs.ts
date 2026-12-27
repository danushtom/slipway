import { projectAt, query, request } from "./api";
import type { Page, ProjectPath } from "./api";

export type Progress = "waiting" | "approval" | "queued" | "running" | "passed" | "failed" | "canceled" | "skipped";

export interface Run {
  number: number;
  name: string;
  /** What its commit is called. */
  title: string;
  repo: string;
  branch: string;
  sha: string;
  trigger: "push" | "pull" | "manual";
  pull: number | null;
  status: Progress;
  /** What is wrong with the pipeline file. */
  error: string | null;
  started_by_name: string;
  created_at: string;
  finished_at: string | null;
}

export interface Step {
  name: string;
  status: Progress;
  started_at: string | null;
  finished_at: string | null;
}

export interface Job {
  key: string;
  needs: string[];
  status: Progress;
  error: string | null;
  environment: string | null;
  approved_by: string | null;
  can_approve: boolean;
  runner: string | null;
  /** Why it is still waiting for a runner, where the server knows. */
  waits_for: string | null;
  steps: Step[];
  started_at: string | null;
  finished_at: string | null;
}

export interface Artifact {
  id: string;
  name: string;
  job: string;
  size: number;
  expires_at: string | null;
}

export interface RunDetail extends Run {
  jobs: Job[];
  artifacts: Artifact[];
}

export interface LogPart {
  id: string;
  step: number;
  text: string;
}

export interface Environment {
  name: string;
  approvers: string[];
  branches: string[];
  deployments: { run: number; job: string; status: Progress; at: string | null }[];
}

export interface Secret {
  name: string;
  environment: string | null;
  updated_at: string;
  updated_by: string;
}

export interface Runner {
  id: string;
  name: string;
  labels: string[];
  version: string;
  created_at: string;
  seen_at: string | null;
}

const at = (path: ProjectPath, number: number) => `${projectAt(path)}/runs/${number}`;
const runnersAt = (org: string) => `/orgs/${encodeURIComponent(org)}/runners`;

export const runs = {
  list: (path: ProjectPath, filters: { repo?: string; branch?: string; sha?: string; status?: string }, after: string | null) => request<Page<Run>>("GET", `${projectAt(path)}/runs${query({ ...filters, after })}`),
  start: (path: ProjectPath, body: { repo: string; branch: string }) => request<Run>("POST", `${projectAt(path)}/runs`, body),
  one: (path: ProjectPath, number: number) => request<RunDetail>("GET", at(path, number)),
  again: (path: ProjectPath, number: number) => request<Run>("POST", `${at(path, number)}/again`),
  stop: (path: ProjectPath, number: number) => request<RunDetail>("POST", `${at(path, number)}/stop`),
  decide: (path: ProjectPath, number: number, job: string, approve: boolean) => request<RunDetail>("POST", `${at(path, number)}/jobs/${encodeURIComponent(job)}/decision`, { approve }),
  log: (path: ProjectPath, number: number, job: string, after: string | null, signal?: AbortSignal) =>
    request<Page<LogPart>>("GET", `${at(path, number)}/jobs/${encodeURIComponent(job)}/log${query({ after })}`, undefined, signal),

  environments: (path: ProjectPath) => request<Environment[]>("GET", `${projectAt(path)}/environments`),
  setEnvironment: (path: ProjectPath, { name, approvers, branches }: Pick<Environment, "name" | "approvers" | "branches">) =>
    request<void>("PUT", `${projectAt(path)}/environments/${encodeURIComponent(name)}`, { approvers, branches }),
  deleteEnvironment: (path: ProjectPath, name: string) => request<void>("DELETE", `${projectAt(path)}/environments/${encodeURIComponent(name)}`),
  secrets: (path: ProjectPath) => request<Secret[]>("GET", `${projectAt(path)}/secrets`),
  setSecret: (path: ProjectPath, body: { name: string; value: string; environment: string | null }) => request<void>("POST", `${projectAt(path)}/secrets`, body),
  deleteSecret: (path: ProjectPath, { name, environment }: Pick<Secret, "name" | "environment">) => request<void>("DELETE", `${projectAt(path)}/secrets/${name}${query({ environment })}`),

  runners: (org: string) => request<Runner[]>("GET", runnersAt(org)),
  addRunner: (org: string, name: string) => request<Runner & { token: string }>("POST", runnersAt(org), { name }),
  deleteRunner: (org: string, id: string) => request<void>("DELETE", `${runnersAt(org)}/${id}`),
};

export const artifactUrl = (path: ProjectPath, run: number, id: string) => `/api${at(path, run)}/artifacts/${id}`;

export const isFinished = (status: Progress) => ["passed", "failed", "canceled", "skipped"].includes(status);

/** "42s", "3m 5s" or "1h 12m". */
export function duration(from: string, to: string | null, now = Date.now()) {
  const seconds = Math.max(0, Math.round(((to ? Date.parse(to) : now) - Date.parse(from)) / 1000));
  const [hours, minutes] = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60];
  if (hours) return `${hours}h ${minutes}m`;
  return minutes ? `${minutes}m ${seconds % 60}s` : `${seconds}s`;
}

/** Puts jobs in columns: each comes after all the jobs it needs. */
export function stagesOf<T extends Pick<Job, "key" | "needs">>(jobs: T[]): T[][] {
  const depth = new Map<string, number>();
  const depthOf = (key: string, seen: string[] = []): number => {
    const known = depth.get(key);
    if (known !== undefined) return known;
    const job = jobs.find((j) => j.key === key);
    if (!job || seen.includes(key)) return -1;
    const found = 1 + Math.max(-1, ...job.needs.map((need) => depthOf(need, [...seen, key])));
    depth.set(key, found);
    return found;
  };
  const stages: T[][] = [];
  for (const job of jobs) (stages[depthOf(job.key)] ??= []).push(job);
  return stages.filter(Boolean);
}

/** Leaves out the codes that colour text in a terminal, and shows only the last state of
 *  lines that were written over, such as progress bars. */
export function plainText(text: string) {
  // oxlint-disable-next-line no-control-regex -- that is what these codes are made of
  const clean = text.replace(/\u001b\[[0-9;?]*[A-Za-z]|\u001b\][^\u0007]*\u0007/g, "").replaceAll("\r\n", "\n");
  return clean.split("\n").map((line) => line.slice(line.lastIndexOf("\r", line.length - 2) + 1).replaceAll("\r", "")).join("\n");
}
