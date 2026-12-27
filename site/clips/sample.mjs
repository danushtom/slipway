// Adds the people and the work that the clips show, on top of the scripts in /scripts:
//   node ../scripts/seed-demo.mjs; node ../scripts/seed-docs.mjs; node ../scripts/seed-code.mjs
//   node clips/sample.mjs
// Everybody in it is made up, and the faces are drawn.
import { readFileSync } from "node:fs";

const BASE = process.env.SLIPWAY_URL ?? "http://127.0.0.1:4000";
const ORG = "/orgs/harbour-works", PROJECT = `${ORG}/projects/HARB`;
const password = readFileSync(new URL("../../scripts/seed-demo.mjs", import.meta.url), "utf8").match(/const PASSWORD = .*?"([^"]+)"/)[1];

async function call(cookie, method, path, body, type = "application/json") {
  const response = await fetch(`${BASE}/api${path}`, { method, headers: { "Content-Type": type, ...(cookie && { Cookie: cookie }) }, body: type === "application/json" ? body && JSON.stringify(body) : body });
  const text = await response.text();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text.slice(0, 200)}`);
  return { data: text ? JSON.parse(text) : null, cookie: response.headers.get("set-cookie")?.split(";")[0] };
}

const who = {};
for (const name of ["maya", "jonas"]) who[name] = await call(null, "POST", "/auth/login", { email: `${name}@example.com`, password });
const maya = who.maya.cookie;
await call(maya, "PUT", `${ORG}/plan`, { plan: "business" }); // six people are too many for Free
for (const [key, name, position] of [["amara", "Amara Diallo", "Product designer"], ["tomas", "Tomás Rivera", "Frontend developer"], ["ingrid", "Ingrid Solberg", "Test engineer"], ["kenji", "Kenji Mori", "DevOps engineer"]]) {
  who[key] = await call(null, "POST", "/auth/signup", { name, email: `${key}@example.com`, password });
  const { token } = (await call(maya, "POST", `${ORG}/invitations`, { email: `${key}@example.com`, role: "member", position })).data;
  await call(who[key].cookie, "POST", `/invitations/${token}/accept`, {});
  await call(maya, "POST", `${PROJECT}/members`, { user_id: who[key].data.id, role: "member" });
}
for (const key in who) await call(who[key].cookie, "PUT", "/me/photo", readFileSync(new URL(`../src/assets/faces/${key}.png`, import.meta.url)), "image/png");

const { items } = (await call(maya, "GET", `${PROJECT}/items?limit=100`)).data;
const numberOf = (title) => items.find((item) => item.title.startsWith(title)).number;
const sprints = (await call(maya, "GET", `${PROJECT}/sprints`)).data;
const list = sprints.sprints ?? sprints.items ?? sprints;
const now = list.find((s) => s.name === "Sprint 1").id, next = list.find((s) => s.name === "Sprint 2").id;
const search = numberOf("Find a free berth"), pay = numberOf("Pay for a stay");
const add = (type, title, parent, state, points, person, sprint_id, tags = [], priority) =>
  call(maya, "POST", `${PROJECT}/items`, { type, title, parent, ...(state && { state }), ...(points && { points }), ...(person && { assignee_id: who[person].data.id }), ...(sprint_id && { sprint_id }), tags, ...(priority && { priority }) });

// The board of the clips starts with these two in progress.
for (const title of ["Double booking", "Email a receipt"]) {
  const { number, rev } = items.find((item) => item.title.startsWith(title));
  await call(maya, "PATCH", `${PROJECT}/items/${number}`, { rev, state: "doing" });
}

await add("story", "Choose arrival and departure dates", search, "done", 5, "tomas", now, ["booking"]);
await add("story", "Show the price per night", pay, "done", 2, "amara", now);
await add("bug", "Berth photos load slowly on phones", search, "done", 2, "kenji", now, ["speed"], 2);
await add("task", "Bring over berths from the old spreadsheet", search, "done", 3, "jonas", now, ["data"]);
await add("story", "Pay by card", pay, "doing", 5, "jonas", now, ["payments"], 2);
await add("story", "Warn about bad weather on booked nights", search, "doing", 3, "tomas", now, ["weather"]);
await add("story", "Cancel up to 24 hours before arrival", pay, "review", 3, "ingrid", now, ["booking"]);
await add("story", "Tide times next to each berth", search, "review", 2, "ingrid", now, ["map"]);
await add("bug", "Search forgets the boat's length", search, "", 1, "tomas", now, ["booking"], 2);
await add("task", "Translate the booking page into Dutch", null, "", 2, "amara", now);
await add("story", "Waiting list for full weekends", search, "", 5, "maya", next, ["booking"]);
await add("story", "One invoice for a whole club", pay, "", 3, "", next, ["payments"]);
await add("story", "Print the day's arrivals for the harbour office", null, "", 2);
await add("task", "Test the map with a screen reader", null, "", 2, "ingrid");
console.log(`Ready to film at ${BASE}/o/harbour-works/p/HARB/board`);
