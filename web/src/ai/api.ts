import { useQuery } from "@tanstack/react-query";
import { ApiError, request } from "../api";

export interface Part { key: string; name: string; about: string; on: boolean }
export interface AiState {
  /** Whether the server has a key. Without one nobody can turn it on. */
  ready: boolean;
  on: boolean;
  /** Whether people may connect AI apps of their own. */
  apps: boolean;
  parts: Part[];
  used: number;
  most: number;
  can_change: boolean;
  examples: string[];
  /** Where AI apps connect to. */
  address: string;
}
export interface Want {
  id: string;
  title: string;
  says: string;
  lines: [string, string][];
  destroys: boolean;
  state: "waiting" | "done" | "refused" | "failed";
  note: string;
}
export type Shown =
  | { kind: "asked"; text: string }
  | { kind: "said"; text: string }
  | { kind: "used"; title: string; failed: boolean }
  | ({ kind: "wants" } & Want);
export interface Chat { id: string; title: string; shown: Shown[]; busy: boolean }
export interface ChatLine { id: string; title: string; at: string }
export interface Finding { level: "alarm" | "look"; title: string; why: string; to: string; ask: string }

export interface Question { app: string; goes_to: string; own_computer: boolean; wants_write: boolean }
export interface Connection { id: string; name: string; can_write: boolean; created_at: string; last_used_at: string | null }
export interface Token extends Connection { expires_at: string | null }

/** What comes while an answer is on its way. */
export type News =
  | { type: "chat"; id: string; title: string }
  | { type: "text"; text: string }
  | { type: "using"; title: string }
  | { type: "wants"; want: Want }
  | { type: "fields"; fields: unknown }
  | { type: "wrong"; error: string }
  | { type: "done"; kept?: boolean };

export const aiApi = {
  state: (org: string) => request<AiState>("GET", `/orgs/${org}/ai`),
  change: (org: string, body: { on: boolean; off: string[]; apps: boolean }) => request<AiState>("PUT", `/orgs/${org}/ai`, body),
  chats: (org: string) => request<ChatLine[]>("GET", `/orgs/${org}/ai/chats`),
  chat: (org: string, id: string) => request<Chat>("GET", `/orgs/${org}/ai/chats/${id}`),
  forget: (org: string, id: string) => request<void>("DELETE", `/orgs/${org}/ai/chats/${id}`),
  watch: (org: string) => request<Finding[]>("GET", `/orgs/${org}/watch`),
  question: (body: Record<string, string>) => request<Question>("POST", "/oauth/ask", body),
  decide: (body: { request: Record<string, string>; allow: boolean; can_write: boolean }) => request<{ to: string }>("POST", "/oauth/decide", body),
  connections: () => request<Connection[]>("GET", "/me/connections"),
  disconnect: (id: string) => request<void>("DELETE", `/me/connections/${id}`),
  tokens: () => request<Token[]>("GET", "/me/tokens"),
  makeToken: (body: { name: string; can_write: boolean; days: number | null }) => request<Token & { token: string }>("POST", "/me/tokens", body),
  dropToken: (id: string) => request<void>("DELETE", `/me/tokens/${id}`),
};

/** Sends something to the AI and passes on what comes back, piece by piece, until it is done. */
export async function listen(path: string, body: unknown, signal: AbortSignal, heard: (news: News) => void) {
  let response: Response;
  try {
    response = await fetch(`/api${path}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body), signal });
  } catch {
    if (signal.aborted) return;
    throw new ApiError(0, "Can't reach the server. Check that it is running.", null);
  }
  if (!response.ok || !response.body) {
    const data = await response.json().catch(() => null);
    throw new ApiError(response.status, data?.error ?? `The server replied with ${response.status}.`, data?.code ?? null);
  }
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let rest = "";
  let done = false;
  try {
    for (;;) {
      const next = await reader.read();
      if (next.done) break;
      const blocks = (rest + next.value).split("\n\n");
      rest = blocks.pop() ?? "";
      for (const block of blocks) {
        // Lines without data only keep the connection open.
        const data = block.split("\n").filter((line) => line.startsWith("data:")).map((line) => line.slice(5)).join("\n");
        if (!data) continue;
        const news = JSON.parse(data) as News;
        done ||= news.type === "done";
        heard(news);
      }
    }
  } catch {
    if (signal.aborted) return;
  }
  if (!done && !signal.aborted) throw new ApiError(0, "The connection broke off before the answer was complete.", null);
}

/** What AI may do here. `has` says whether a part of it is there for this person. */
export function useAi(org: string) {
  const state = useQuery({ queryKey: ["ai", org], queryFn: () => aiApi.state(org), staleTime: 60_000 }).data;
  const has = (part: string) => !!state?.ready && state.on && state.parts.some((one) => one.key === part && one.on);
  return { state, has };
}
