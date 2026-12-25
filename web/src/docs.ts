import { projectAt, query, request } from "./api";
import type { ProjectPath } from "./api";

export interface Leaf {
  id: string;
  title: string;
  parent: string | null;
}

export interface WikiPage extends Leaf {
  body: string;
  rev: number;
  updated_at: string;
  updated_by_name: string;
}

export interface PageVersion {
  rev: number;
  title: string;
  by_name: string;
  at: string;
  body?: string;
}

const at = (path: ProjectPath, id = "") => `${projectAt(path)}/pages${id && `/${id}`}`;

export const docs = {
  list: (path: ProjectPath) => request<Leaf[]>("GET", at(path)),
  page: (path: ProjectPath, id: string) => request<WikiPage>("GET", at(path, id)),
  create: (path: ProjectPath, body: { title: string; body: string; parent: string | null }) => request<WikiPage>("POST", at(path), body),
  update: (path: ProjectPath, id: string, body: { rev?: number; title?: string; body?: string; mentions?: string[]; parent?: string | null; before?: string }) =>
    request<WikiPage>("PATCH", at(path, id), body),
  remove: (path: ProjectPath, id: string) => request<void>("DELETE", at(path, id)),
  versions: (path: ProjectPath, id: string) => request<PageVersion[]>("GET", `${at(path, id)}/versions`),
  version: (path: ProjectPath, id: string, rev: number) => request<PageVersion>("GET", `${at(path, id)}/versions/${rev}`),
  search: (path: ProjectPath, q: string) => request<{ id: string; title: string; part: string }[]>("GET", `${at(path, "search")}${query({ q })}`),
};

export interface Twig extends Leaf {
  children: Twig[];
}

/** Puts pages under the page they belong to, keeping their order. */
export function treeOf(pages: Leaf[]): Twig[] {
  const twigs = new Map(pages.map((page) => [page.id, { ...page, children: [] as Twig[] }]));
  const top: Twig[] = [];
  for (const twig of twigs.values()) (twigs.get(twig.parent ?? "")?.children ?? top).push(twig);
  return top;
}

/** The pages above one, from the top down. */
export function above(pages: Leaf[], id: string): Leaf[] {
  const path: Leaf[] = [];
  let page = pages.find((p) => p.id === id);
  while (page?.parent && path.length < 50) {
    const { parent } = page;
    page = pages.find((p) => p.id === parent);
    if (page) path.unshift(page);
  }
  return path;
}
