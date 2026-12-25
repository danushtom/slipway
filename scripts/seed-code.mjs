// Adds a repository with some history and pull requests to the demo project. Needs Git.
// Run it after seed-demo.mjs, against the same server: node scripts/seed-code.mjs
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const BASE = process.env.SLIPWAY_URL ?? "http://127.0.0.1:4000";
const PASSWORD = "demo-only-password";
const PROJECT = "/orgs/harbour-works/projects/HARB";

async function call(cookie, method, path, body) {
  const response = await fetch(`${BASE}/api${path}`, {
    method,
    headers: { "Content-Type": "application/json", ...(cookie && { Cookie: cookie }) },
    body: body && JSON.stringify(body),
  });
  const data = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${data?.error}`);
  return { data, cookie: response.headers.get("set-cookie")?.split(";")[0] };
}

async function person(name, email) {
  const { cookie, data } = await call(null, "POST", "/auth/login", { email, password: PASSWORD });
  const { token, id } = (await call(cookie, "POST", "/me/tokens", { name: "Demo script", can_write: true, days: 1 })).data;
  return {
    id: data.id,
    do: async (method, path, body) => (await call(cookie, method, PROJECT + path, body)).data,
    remote: `${BASE.replace("://", `://demo:${token}@`)}/git/harbour-works/HARB/booking-site.git`,
    git: ["-c", `user.name=${name}`, "-c", `user.email=${email}`],
    done: () => call(cookie, "DELETE", `/me/tokens/${id}`),
  };
}

const maya = await person("Maya Okafor", "maya@example.com");
const jonas = await person("Jonas Lind", "jonas@example.com");
const items = (await maya.do("GET", "/items?limit=100")).items;
const about = (words) => items.find((i) => i.title.toLowerCase().includes(words))?.number ?? items[0].number;

await maya.do("POST", "/repos", { name: "booking-site", description: "The website skippers use to book a berth" });
const folder = mkdtempSync(join(tmpdir(), "slipway-demo-"));
const git = (who, ...args) => execFileSync("git", [...who.git, ...args], { cwd: folder, stdio: "pipe" }).toString();
let hours = 200;
function commit(who, message, files) {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(folder, name)), { recursive: true });
    writeFileSync(join(folder, name), text);
  }
  hours -= 20;
  const at = new Date(Date.now() - hours * 3_600_000).toISOString();
  git(who, "add", ".");
  execFileSync("git", [...who.git, "commit", "-q", "-m", message], { cwd: folder, env: { ...process.env, GIT_AUTHOR_DATE: at, GIT_COMMITTER_DATE: at } });
}

const map = `// Draws the berths of a marina on a canvas.
export function drawBerths(canvas, berths) {
  const pen = canvas.getContext("2d");
  for (const berth of berths) {
    pen.fillStyle = berth.free ? "green" : "red";
    pen.fillRect(berth.x, berth.y, berth.width, berth.length);
  }
}
`;
const pipeline = `name: Check
on: { push: [main], pull_request: [main] }
jobs:
  test:
    image: node:24
    steps:
      - name: Look at the files
        run: ls -R src docs
      - name: Test the prices
        run: |
          for nights in 1 2 7; do
            echo "$nights nights: ok"
            sleep 1
          done
          mkdir -p out && echo "3 passed" > out/report.txt
    artifacts: out/
  lint:
    steps: ["grep -rn 'TODO' src || echo 'Nothing left to do'"]
  publish:
    needs: [test, lint]
    only: main
    environment: production
    steps: ["cat out/report.txt", "echo Published $SLIPWAY_SHA"]
`;
const price = `/** Price of a stay in cents. */
export function price(nights: number, metres: number): number {
  const perNight = metres <= 8 ? 2400 : 3600;
  return nights * perNight;
}
`;
try {
  git(maya, "init", "-q", "-b", "main");
  commit(maya, "Start the booking site", {
    "README.md": `# Booking site\n\nThe website skippers use to **book a berth**.\n\n## Getting started\n\n\`\`\`sh\nnpm install\nnpm run dev\n\`\`\`\n\n| Folder | What is in it |\n| --- | --- |\n| [src](src/map.js) | The website |\n| docs | How it works |\n\nWork is planned in HARB-${about("berth")}.\n`,
    "package.json": `{\n  "name": "booking-site",\n  "private": true,\n  "scripts": { "dev": "vite", "test": "vitest run" }\n}\n`,
    ".gitignore": "node_modules\ndist\n",
    ".slipway.yml": pipeline,
    "src/map.js": map,
    "docs/berths.md": "# Berths\n\nBerths 1 to 24 are at the north pier.\n",
  });
  commit(jonas, `Work out what a stay costs\n\nFor HARB-${about("berth")}.`, { "src/price.ts": price });
  commit(maya, "Describe how prices work", { "docs/prices.md": "# Prices\n\n- Up to 8 metres: 24 euros a night\n- Longer: 36 euros a night\n" });
  // Publishing takes a yes from Maya.
  await maya.do("PUT", "/environments/production", { approvers: [maya.id], branches: ["main"] });
  git(maya, "push", "-q", maya.remote, "main");

  const outlines = about("berth outlines");
  git(jonas, "switch", "-q", "-c", `harb-${outlines}-berth-outlines`);
  commit(jonas, `Draw berths with an outline (HARB-${outlines})`, { "src/map.js": map.replace(`    pen.fillRect(`, `    pen.strokeStyle = "black";\n    pen.strokeRect(berth.x, berth.y, berth.width, berth.length);\n    pen.fillRect(`) });
  commit(jonas, "Add a pattern to berths that are taken", { "src/map.js": map.replace(`"green" : "red"`, `"#0f766e" : taken(pen)`) + `\n/** Stripes, so that red and green need not be told apart. */\nfunction taken(pen) {\n  const tile = new OffscreenCanvas(8, 8);\n  const ink = tile.getContext("2d");\n  ink.strokeStyle = "#b91c1c";\n  ink.moveTo(0, 8);\n  ink.lineTo(8, 0);\n  ink.stroke();\n  return pen.createPattern(tile, "repeat");\n}\n` });
  git(jonas, "push", "-q", jonas.remote, "HEAD");

  git(maya, "switch", "-q", "main");
  git(maya, "switch", "-q", "-c", "long-stays");
  commit(maya, "Make long stays cheaper", { "src/price.ts": price.replace("  return nights * perNight;", "  const discount = nights >= 7 ? 0.9 : 1;\n  return Math.round(nights * perNight * discount);") });
  git(maya, "push", "-q", maya.remote, "HEAD");

  const first = await jonas.do("POST", "/repos/booking-site/pulls", {
    title: "Draw berths so that everyone can tell them apart",
    description: `Taken berths now have **stripes**, not just another colour.\n\n- [x] Outline around each berth\n- [x] Stripes for taken ones\n- [ ] A legend below the map\n\nFor HARB-${outlines}.`,
    source: `harb-${outlines}-berth-outlines`, target: "main", reviewers: [maya.id],
  });
  const place = { path: "src/map.js", old: false, line: 5, text: `    pen.fillStyle = berth.free ? "#0f766e" : taken(pen);` };
  const { id } = await maya.do("POST", `/repos/booking-site/pulls/${first.number}/comments`, { body: "This makes a new pattern for every berth. Could it be made once, before the loop?", place });
  await jonas.do("POST", `/repos/booking-site/pulls/${first.number}/comments`, { body: "Good point, I'll move it.", parent: id });
  await maya.do("POST", "/repos/booking-site/pulls", { title: "Make long stays cheaper", description: "Ten percent off from the seventh night.", source: "long-stays", target: "main", reviewers: [jonas.id] });
  await maya.do("PATCH", "/repos/booking-site", { rules: [{ branch: "main", approvals: 1, needs_item: false, needs_resolved: true, reset_on_push: false }] });
} finally {
  rmSync(folder, { recursive: true, force: true });
  await Promise.all([maya.done(), jonas.done()]);
}
console.log(`Demo repository ready at ${BASE}/o/harbour-works/p/HARB/code/booking-site`);
