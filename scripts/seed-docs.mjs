// Adds pages, test cases and a test run to the demo project.
// Run it after seed-demo.mjs, against the same server: node scripts/seed-docs.mjs
const BASE = process.env.SLIPWAY_URL ?? "http://127.0.0.1:4000";
const PROJECT = `${BASE}/api/orgs/harbour-works/projects/HARB`;
const headers = { "Content-Type": "application/json" };
const login = await fetch(`${BASE}/api/auth/login`, { method: "POST", headers, body: JSON.stringify({ email: "maya@example.com", password: "demo-only-password" }) });
if (!login.ok) throw new Error("Run seed-demo.mjs first.");
headers.Cookie = login.headers.get("set-cookie").split(";")[0];
async function send(method, path, body) {
  const response = await fetch(PROJECT + path, { method, headers, body: body && JSON.stringify(body) });
  const data = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${data.error}`);
  return data;
}

const page = async (title, body, parent) => (await send("POST", "/pages", { title, body, parent: parent ?? null })).id;
const home = await page("Harbour Booking", "Skippers reserve a berth online instead of calling the office.\n\n## Where to find things\n\n- How a berth is chosen: see **Berths**\n- What to do when something breaks: see **On call**\n\nThe plan is on the board, starting with HARB-1.\n");
const berths = await page("Berths", "| Pier | Berths | Longest boat |\n| --- | --- | --- |\n| North | 1 to 24 | 12 m |\n| South | 25 to 40 | 18 m |\n\n> Berth 17 has no electricity until spring.\n", home);
await page("Prices", "1. Up to 8 metres: 24 euros a night\n2. Longer: 36 euros a night\n\nThe code is in `src/price.ts`.\n", berths);
await page("On call", "- [ ] Look at the last pipeline run\n- [ ] Tell the harbour office\n- [ ] Write down what happened here\n");

const test = (title, area, ...steps) => send("POST", "/tests", { title, area, steps: steps.map(([action, expected]) => ({ action, expected })) });
await test("Reserve a berth for two nights", "Booking", ["Choose dates two days apart", "Free berths are shown"], ["Choose a free berth and confirm", "A page with a booking number appears"]);
await test("A berth can't be booked twice", "Booking", ["Open the same berth in two windows", ""], ["Confirm in both", "The second one says that it is taken"]);
await test("Dates are right in other time zones", "Booking", ["Set the computer to New York time and book a night", "The same dates are shown in the email"]);
await test("Pay by card", "Payment", ["Pay with a test card", "A receipt arrives by email"]);
const run = await send("POST", "/test-runs", { name: "Before the spring release", areas: [] });
const result = (at, body) => send("PUT", `/test-runs/${run.number}/results/${run.results[at].case_id}`, { note: "", bug: null, ...body });
await result(0, { outcome: "passed" });
await result(1, { outcome: "failed", note: "Both windows said the booking was confirmed." });
console.log(`Pages and tests ready at ${BASE}/o/harbour-works/p/HARB/docs`);
