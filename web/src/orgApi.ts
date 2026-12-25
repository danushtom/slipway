import { projectAt, query, request } from "./api";
import type { Page, ProjectPath } from "./api";

export interface AuditEntry {
  id: string;
  at: string;
  actor_name: string;
  action: string;
  target: string;
}

export interface Delivery {
  id: string;
  event: string;
  status: "waiting" | "sent" | "failed";
  tries: number;
  answer: string | null;
  at: string;
}

export interface Hook {
  id: string;
  url: string;
  events: string[];
  active: boolean;
  deliveries: Delivery[];
}

export type HookInput = Pick<Hook, "url" | "events" | "active">;

const hooksAt = (path: ProjectPath, id = "") => `${projectAt(path)}/hooks${id && `/${id}`}`;

export const orgApi = {
  audit: (org: string, after: string | null) => request<Page<AuditEntry>>("GET", `/orgs/${encodeURIComponent(org)}/audit${query({ after })}`),
  hooks: (path: ProjectPath) => request<Hook[]>("GET", hooksAt(path)),
  createHook: (path: ProjectPath, body: HookInput) => request<{ id: string; secret: string }>("POST", hooksAt(path), body),
  updateHook: (path: ProjectPath, id: string, body: HookInput) => request<void>("PUT", hooksAt(path, id), body),
  deleteHook: (path: ProjectPath, id: string) => request<void>("DELETE", hooksAt(path, id)),
  pingHook: (path: ProjectPath, id: string) => request<void>("POST", `${hooksAt(path, id)}/ping`),
  sendAgain: (path: ProjectPath, id: string, delivery: string) => request<void>("POST", `${hooksAt(path, id)}/deliveries/${encodeURIComponent(delivery)}/again`),
};
