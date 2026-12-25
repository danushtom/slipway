import { strFromU8, unzipSync } from "fflate";
import type { Leaf } from "./docs";

/** A Markdown file on its way to become a page. */
export interface PageFile {
  title: string;
  body: string;
  /** Titles of the pages above it, from the top down. */
  above: string[];
}

const MOST = 50 * 1024 * 1024;
const isMarkdown = (path: string) => /\.(md|markdown)$/i.test(path) && !path.split("/").some((part) => part.startsWith(".") || part === "__MACOSX" || part === "node_modules");

/** Reads what is written above the text between lines of dashes, and leaves it out. */
function split(text: string) {
  const found = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(text);
  if (!found) return { title: null, body: text };
  const line = /^title:\s*(.+)$/m.exec(found[1]!)?.[1]?.trim();
  let title = line ?? null;
  if (line?.startsWith('"')) {
    try { title = JSON.parse(line) as string; } catch { /* Then it is taken as it is written. */ }
  } else if (line?.startsWith("'")) title = line.replace(/^'|'$/g, "").replaceAll("''", "'");
  return { title, body: text.slice(found[0].length) };
}

/** Turns files with their paths into pages. A page "Guide.md" has the ones in the folder
 *  "Guide" under it, and so has a folder with a file called "index" or "README". */
export function pagesFrom(files: { path: string; text: string }[]): PageFile[] {
  const clean = files.map(({ path, text }) => ({ parts: path.replaceAll("\\", "/").split("/").filter(Boolean), ...split(text.replace(/^\uFEFF/, "")) }));
  const pages = new Map<string, PageFile & { depth: number }>();
  const titles = new Map<string, string>();
  const nameOf = (parts: string[]) => parts.join("/").toLowerCase();
  const own = clean.map(({ parts, title, body }) => {
    const name = parts.at(-1)!.replace(/\.(md|markdown)$/i, "");
    const folder = parts.slice(0, -1);
    const place = /^(index|readme)$/i.test(name) && folder.length > 0 ? folder : [...folder, name];
    titles.set(nameOf(place), (title || place.at(-1)!).slice(0, 200));
    return { place, body };
  });
  const titleOf = (place: string[]) => titles.get(nameOf(place)) ?? place.at(-1)!;
  const add = (place: string[], body: string | null) => {
    const old = pages.get(nameOf(place));
    if (old) { if (body !== null) old.body = body; return; }
    if (place.length > 1) add(place.slice(0, -1), null);
    pages.set(nameOf(place), { title: titleOf(place), body: body ?? "", above: place.slice(0, -1).map((_, i) => titleOf(place.slice(0, i + 1))), depth: place.length });
  };
  for (const { place, body } of own) add(place, body.trim());
  // Those above first, and otherwise in the order they came in.
  return [...pages.values()].sort((a, b) => a.depth - b.depth).map(({ title, body, above }) => ({ title, body, above }));
}

/** Reads Markdown files, a folder of them, or a ZIP file. */
export async function readPages(files: File[]): Promise<PageFile[]> {
  const texts: { path: string; text: string }[] = [];
  if (files.reduce((sum, file) => sum + file.size, 0) > MOST) throw new Error("That is more than 50 MB. Bring it in in parts.");
  for (const file of files) {
    if (/\.zip$/i.test(file.name)) {
      let left = MOST * 2;
      const wanted = (entry: { name: string; originalSize: number }) => {
        if (!isMarkdown(entry.name)) return false;
        left -= entry.originalSize;
        if (left < 0) throw new Error("There is too much text in this file. Bring it in in parts.");
        return true;
      };
      const inside = unzipSync(new Uint8Array(await file.arrayBuffer()), { filter: wanted });
      for (const [path, bytes] of Object.entries(inside)) texts.push({ path, text: strFromU8(bytes) });
    } else {
      // A folder that was chosen is not a page itself.
      const path = file.webkitRelativePath ? file.webkitRelativePath.split("/").slice(1).join("/") : file.name;
      if (isMarkdown(path)) texts.push({ path, text: await file.text() });
    }
  }
  if (texts.length === 0) throw new Error("There are no Markdown files here. Their names end in .md.");
  return pagesFrom(texts);
}

/** Finds the page that a file would write over: the same title in the same place. */
export function pageAt(pages: Leaf[], under: string | null, titles: string[]): Leaf | null {
  let parent = under;
  let found: Leaf | null = null;
  for (const title of titles) {
    found = pages.find((p) => p.parent === parent && p.title.toLowerCase() === title.toLowerCase()) ?? null;
    if (!found) return null;
    parent = found.id;
  }
  return found;
}
