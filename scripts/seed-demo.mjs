// Fills a running Slipway server with sample data, through its public API.
//
// Start the server on a separate database first, so this never mixes with real work:
//   $env:SLIPWAY_DB = "slipway_demo"; cargo run
// Then: node scripts/seed-demo.mjs
//
// Add --large for 300 more items and 45 comments, to try out long lists.
//
// These accounts are for local demos only.
const BASE = process.env.SLIPWAY_URL ?? "http://127.0.0.1:4000";
const PASSWORD = "demo-only-password";

async function call(cookie, method, path, body) {
  const response = await fetch(`${BASE}/api${path}`, {
    method,
    headers: { "Content-Type": "application/json", ...(cookie && { Cookie: cookie }) },
    body: body && JSON.stringify(body),
  });
  const data = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${data.error}`);
  return { data, cookie: response.headers.get("set-cookie")?.split(";")[0] };
}

const signUp = (name, email) => call(null, "POST", "/auth/signup", { name, email, password: PASSWORD });
const day = (offset) => {
  const date = new Date();
  date.setDate(date.getDate() + offset);
  return date.toLocaleDateString("en-CA"); // YYYY-MM-DD in local time
};

const maya = await signUp("Maya Okafor", "maya@example.com");
const jonas = await signUp("Jonas Lind", "jonas@example.com");
const post = async (path, body, as = maya) => (await call(as.cookie, "POST", path, body)).data;

// Two organisations: Maya owns one and is a plain member of the other.
const join = async (owner, guest, slug, role, position) => {
  const { token } = await post(`/orgs/${slug}/invitations`, { email: guest.data.email, role, position }, owner);
  await post(`/invitations/${token}/accept`, {}, guest);
};
await post("/orgs", { name: "Harbour Works", slug: "harbour-works" });
await join(maya, jonas, "harbour-works", "member", "Backend developer");
await call(maya.cookie, "PATCH", `/orgs/harbour-works/members/${maya.data.id}`, { position: "Product owner" });
await post("/orgs", { name: "North Pier Club", slug: "north-pier" }, jonas);
await join(jonas, maya, "north-pier", "member", "Volunteer");
await post("/orgs/north-pier/projects", { key: "REGA", name: "Summer regatta" }, jonas);
await post("/orgs/north-pier/projects", { key: "COMM", name: "Committee only" }, jonas);
await post("/orgs/north-pier/projects/REGA/members", { user_id: maya.data.id, role: "viewer" }, jonas);

await post("/orgs/harbour-works/projects", { key: "HARB", name: "Harbour Booking", description: "Berth reservations for small marinas" });
await post("/orgs/harbour-works/projects/HARB/members", { user_id: jonas.data.id, role: "member" });
const now = await post("/orgs/harbour-works/projects/HARB/sprints", { name: "Sprint 1", goal: "A skipper can reserve a berth", start: day(-4), end: day(9) });
const next = await post("/orgs/harbour-works/projects/HARB/sprints", { name: "Sprint 2", start: day(10), end: day(23) });

const add = async (type, title, parent, extra = {}) =>
  (await post("/orgs/harbour-works/projects/HARB/items", { type, title, parent, ...extra })).number;
const m = { assignee_id: maya.data.id };
const j = { assignee_id: jonas.data.id };
const s1 = { sprint_id: now.id };
const s2 = { sprint_id: next.id };

const epic = await add("epic", "Online berth booking");
const search = await add("feature", "Find a free berth", epic);
const pay = await add("feature", "Pay for a stay", epic);
const map = await add("story", "Show free berths on a harbour map", search, { ...s1, ...m, state: "doing", points: 5, priority: 2, tags: ["map"] });
await add("task", "Draw berth outlines from survey data", map, { ...s1, ...j, state: "done", points: 2 });
await add("task", "Colour berths by availability", map, { ...s1, ...m, state: "doing", points: 1 });
await add("story", "Filter berths by boat length and draught", search, { ...s1, ...j, state: "review", points: 3 });
await add("bug", "Double booking when two skippers confirm at once", search, { ...s1, ...j, priority: 1, points: 3, tags: ["data"] });
await add("story", "Hold a berth for ten minutes during checkout", pay, { ...s1, points: 3, tags: ["payments"] });
await add("story", "Email a receipt after payment", pay, { ...s2, points: 2, tags: ["email", "payments"] });
await add("bug", "Dates shift by a day for visitors in other time zones", null, { ...s2, priority: 2 });
await add("task", "Write the harbour office quick guide", null);
const comments = `/orgs/harbour-works/projects/HARB/items/${map}/comments`;
await post(comments, { body: "The survey files are in metres, so no conversion is needed." }, jonas);
await post(comments, { body: "@Maya Okafor can you check the colours for people who can't tell red from green?", mentions: [maya.data.id] }, jonas);
await fetch(`${BASE}/api/orgs/harbour-works/projects/HARB/items/${map}/attachments?name=survey-notes.txt`, {
  method: "POST",
  headers: { Cookie: jonas.cookie },
  body: "Berths 1 to 24 were measured from the north pier.\n",
});

if (process.argv.includes("--large")) {
  const parts = ["Check", "Move", "Rename", "Test", "Document", "Speed up", "Simplify"];
  const things = ["tide tables", "the price list", "mooring photos", "the sign-in page", "weather alerts", "booking emails"];
  const states = ["todo", "todo", "doing", "review", "done"];
  for (let start = 0; start < 300; start += 20) {
    await Promise.all(
      Array.from({ length: 20 }, (_, i) => start + i).map((n) =>
        add("task", `${parts[n % parts.length]} ${things[n % things.length]} (${n + 1})`, null, { state: states[n % states.length] }),
      ),
    );
  }
  for (let n = 1; n <= 45; n++) await post(`/orgs/harbour-works/projects/HARB/items/${map}/comments`, { body: `Progress note ${n}` });
}

console.log(`Demo project ready at ${BASE}/o/harbour-works/p/HARB/board`);
