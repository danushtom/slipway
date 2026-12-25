import { projectAt, query, request } from "./api";
import type { Page, ProjectPath } from "./api";

export interface TestStep {
  action: string;
  expected: string;
}

export interface TestCase {
  id: string;
  number: number;
  title: string;
  area: string;
  steps: TestStep[];
  items: number[];
  rev: number;
  updated_at: string;
}

export type Outcome = "passed" | "failed" | "blocked" | "skipped";

export interface TestRun {
  number: number;
  name: string;
  open: boolean;
  created_by_name: string;
  created_at: string;
  tally: Record<Outcome | "total", number>;
}

export interface TestResult {
  case_id: string;
  number: number;
  title: string;
  area: string;
  steps: TestStep[];
  outcome: Outcome | null;
  note: string;
  bug: number | null;
  by_name: string | null;
  at: string | null;
}

export interface TestRunDetail extends TestRun {
  results: TestResult[];
}

export type CaseInput = Pick<TestCase, "title" | "area" | "steps" | "items"> & { rev?: number };

const cases = (path: ProjectPath) => `${projectAt(path)}/tests`;
const testRuns = (path: ProjectPath) => `${projectAt(path)}/test-runs`;

export const testing = {
  cases: (path: ProjectPath, filters: { q?: string; area?: string }, after: string | null) => request<Page<TestCase>>("GET", `${cases(path)}${query({ ...filters, after })}`),
  areas: (path: ProjectPath) => request<string[]>("GET", `${cases(path)}/areas`),
  createCase: (path: ProjectPath, body: CaseInput) => request<TestCase>("POST", cases(path), body),
  updateCase: (path: ProjectPath, number: number, body: CaseInput) => request<TestCase>("PUT", `${cases(path)}/${number}`, body),
  deleteCase: (path: ProjectPath, number: number) => request<void>("DELETE", `${cases(path)}/${number}`),
  runs: (path: ProjectPath, after: string | null) => request<Page<TestRun>>("GET", `${testRuns(path)}${query({ after })}`),
  run: (path: ProjectPath, number: number) => request<TestRunDetail>("GET", `${testRuns(path)}/${number}`),
  createRun: (path: ProjectPath, body: { name: string; areas: string[] }) => request<TestRunDetail>("POST", testRuns(path), body),
  setOpen: (path: ProjectPath, number: number, open: boolean) => request<TestRunDetail>("PATCH", `${testRuns(path)}/${number}`, { open }),
  deleteRun: (path: ProjectPath, number: number) => request<void>("DELETE", `${testRuns(path)}/${number}`),
  setResult: (path: ProjectPath, number: number, caseId: string, body: { outcome: Outcome | null; note: string; bug: number | null }) =>
    request<void>("PUT", `${testRuns(path)}/${number}/results/${caseId}`, body),
};

export function tallyOf(results: Pick<TestResult, "outcome">[]): TestRun["tally"] {
  const tally = { total: results.length, passed: 0, failed: 0, blocked: 0, skipped: 0 };
  for (const { outcome } of results) if (outcome) tally[outcome]++;
  return tally;
}

/** What a bug that was found by a test says: how to get there, and what went wrong. */
export function bugText({ title, steps, note, number }: Pick<TestResult, "title" | "steps" | "note" | "number">, run: string) {
  const lines = steps.map((step, i) => `${i + 1}. ${step.action}${step.expected ? `\n   Expected: ${step.expected}` : ""}`);
  return [note, `Found with test T-${number} (${title}) in ${run}.`, lines.length ? `Steps:\n${lines.join("\n")}` : ""].filter(Boolean).join("\n\n");
}
