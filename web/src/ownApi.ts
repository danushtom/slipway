import { request } from "./api";

/** What people agree to, and who is behind it. Written in Markdown. */
export interface LegalTexts {
  name: string;
  address: string;
  email: string;
  officer: string;
  date: string;
  terms: string;
  privacy: string;
  processing: string;
}

/** Names of the organisations that deleting an account would touch. */
export interface Leaving {
  /** Deleted with it, as nobody else is in them. */
  deleted: string[];
  /** These need another owner first. */
  stuck: string[];
}

export const ownApi = {
  legal: () => request<LegalTexts>("GET", "/legal"),
  agree: (date: string) => request<void>("POST", "/me/agree", { date }),
  leaving: () => request<Leaving>("GET", "/me/leaving"),
  deleteAccount: (body: { email: string; password: string }) => request<void>("POST", "/me/delete", body),
  stopMail: (token: string) => request<void>("POST", `/mail/stop/${encodeURIComponent(token)}`),
};
