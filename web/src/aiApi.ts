import { request } from "./api";

/** What an app that wants to connect says about itself. */
export interface Question {
  app: string;
  goes_to: string;
  own_computer: boolean;
  wants_write: boolean;
}

/** An AI app that acts for the person. */
export interface Connection {
  id: string;
  name: string;
  can_write: boolean;
  created_at: string;
  last_used_at: string | null;
}

export const aiApi = {
  ask: (body: Record<string, string>) => request<Question>("POST", "/oauth/ask", body),
  decide: (body: { request: Record<string, string>; allow: boolean; can_write: boolean }) => request<{ to: string }>("POST", "/oauth/decide", body),
  connections: () => request<Connection[]>("GET", "/me/connections"),
  disconnect: (id: string) => request<void>("DELETE", `/me/connections/${id}`),
};
