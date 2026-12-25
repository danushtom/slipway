// Writes web/public/licences.txt: every part that Slipway is delivered with, and its licence.
// Most licences ask for exactly that. Run it again after adding or updating packages:
//   node scripts/licences.mjs
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const web = join(root, "web");

/** The licence files of a package. Of several to choose from, MIT is enough. */
function texts(folder) {
  const names = readdirSync(folder).filter((name) => /^(licen[cs]e|copying|notice|unlicense)/i.test(name) && !/\.(rs|js|ts|json|html)$/i.test(name));
  const mit = names.filter((name) => /mit/i.test(name));
  const some = mit.length ? [...mit, ...names.filter((name) => /^notice/i.test(name))] : names;
  return some.flatMap((name) => {
    try {
      return [readFileSync(join(folder, name), "utf8").replace(/\r\n/g, "\n").trim()];
    } catch {
      return []; // A folder with that name.
    }
  });
}

/** Everything the server and the runner are compiled from. */
function crates() {
  const about = JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-unknown-linux-gnu"], { cwd: root, maxBuffer: 1 << 28 }));
  const packages = new Map(about.packages.map((p) => [p.id, p]));
  const nodes = new Map(about.resolve.nodes.map((n) => [n.id, n]));
  const seen = new Set();
  const visit = (id) => {
    if (seen.has(id)) return;
    seen.add(id);
    for (const dep of nodes.get(id).deps) if (dep.dep_kinds.some((d) => d.kind === null)) visit(dep.pkg);
  };
  about.workspace_members.forEach(visit);
  return [...seen].filter((id) => !about.workspace_members.includes(id)).map((id) => {
    const p = packages.get(id);
    return { name: p.name, version: p.version, licence: p.license ?? "see below", source: p.repository, texts: texts(dirname(p.manifest_path)) };
  });
}

/** Everything that ends up in the pages: what the bundler says it took in, and the styles. */
function modules() {
  const out = mkdtempSync(join(tmpdir(), "slipway-licences-"));
  try {
    execFileSync(process.execPath, [join(web, "node_modules/vite/bin/vite.js"), "build", "--sourcemap", "--outDir", out, "--emptyOutDir", "--logLevel", "error"], { cwd: web, stdio: "inherit" });
    const names = new Set(["@fontsource-variable/geist", "shadcn", "tailwindcss", "tw-animate-css"]);
    for (const file of readdirSync(join(out, "assets")).filter((name) => name.endsWith(".map"))) {
      for (const source of JSON.parse(readFileSync(join(out, "assets", file), "utf8")).sources) {
        const found = /.*node_modules\/((?:@[^/]+\/)?[^/]+)/.exec(source);
        if (found) names.add(found[1]);
      }
    }
    return [...names].filter((name) => existsSync(join(web, "node_modules", name, "package.json"))).map((name) => {
      const folder = join(web, "node_modules", name);
      const p = JSON.parse(readFileSync(join(folder, "package.json"), "utf8"));
      const source = typeof p.repository === "string" ? p.repository : p.repository?.url;
      return { name, version: p.version, licence: p.license ?? "see below", source: source?.replace(/^git\+/, "").replace(/\.git$/, "") ?? p.homepage, texts: texts(folder) };
    });
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}

const parts = [["The server and the runner", crates()], ["The interface", modules()]];
const shared = new Map();
let text = `Slipway is made with the work of others. These are all the parts it is delivered with, and
the licences they come under. The source of every part is at the address next to it.

`;
for (const [title, list] of parts) {
  list.sort((a, b) => a.name.localeCompare(b.name));
  text += `${title.toUpperCase()}\n\n`;
  for (const part of list) {
    text += `${part.name} ${part.version}: ${part.licence}${part.source ? `, ${part.source}` : ""}\n`;
    for (const licence of part.texts) shared.set(licence, [...(shared.get(licence) ?? []), part.name]);
  }
  text += "\n";
}
text += "THE LICENCES\n";
for (const [licence, names] of [...shared].sort(([, a], [, b]) => a[0].localeCompare(b[0]))) {
  text += `\n${"=".repeat(80)}\n${[...new Set(names)].join(", ")}\n${"-".repeat(80)}\n\n${licence}\n`;
}
writeFileSync(join(web, "public/licences.txt"), text);
const without = parts.flatMap(([, list]) => list).filter((part) => part.texts.length === 0);
console.log(`${parts.map(([title, list]) => `${title}: ${list.length} parts`).join(", ")}. ${Math.round(text.length / 1024)} KB.`);
if (without.length) console.log(`Without a licence file of their own: ${without.map((p) => `${p.name} (${p.licence})`).join(", ")}`);
