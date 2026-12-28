// The clips on the Slipway website. Film one or all:
//   node clips/scenes.mjs            all
//   node clips/scenes.mjs board test some
// They need a running Slipway with sample data; clips/README.md says how to get it.
import { readFileSync } from "node:fs";
import { film } from "./studio.mjs";

const BASE = process.env.SLIPWAY_URL ?? "http://127.0.0.1:4000";
const HARB = "/o/harbour-works/p/HARB";
const password = readFileSync(new URL("../../scripts/seed-demo.mjs", import.meta.url), "utf8").match(/const PASSWORD = .*?"([^"]+)"/)[1];

const at = (path, ready) => async (page) => {
  await page.goto(BASE, { waitUntil: "networkidle2" });
  await page.evaluate((password) => fetch("/api/auth/login", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ email: "maya@example.com", password }) }), password);
  await page.goto(BASE + HARB + path, { waitUntil: "load" });
  await page.waitForSelector(ready);
  await new Promise((done) => setTimeout(done, 900));
};
const card = (title) => `[data-number]text=${title}`;
/** Cards start with their number, so they are found by what comes after it. */
const numberOf = (hand, title) => hand.page.evaluate((title) => [...document.querySelectorAll("[data-number]")].find((e) => e.textContent.includes(title)).dataset.number, title);

const scenes = {
  // Two cards move, and the columns count along.
  board: {
    open: at("/board", "[data-number]"),
    async scene(hand) {
      const pick = async (title) => `[data-number='${await numberOf(hand, title)}']`;
      await hand.wait(350);
      await hand.drag(await pick("Search forgets"), await pick("Email a receipt"), { ghost: true, dy: 0.12 });
      await hand.drag(await pick("Tide times"), await pick("Draw berth outlines"), { ghost: true, dy: 0.12 });
      await hand.click(await pick("Double booking"), { dy: 0.3, then: 700 });
      await hand.look("[aria-label^='State:']", { scale: 1.55, ms: 1000 });
      await hand.click("[aria-label^='State:']", { then: 450 });
      await hand.click("[role=option]:nth-of-type(3)", { then: 900 });
      await hand.look(null, { ms: 900 });
      await hand.wait(900);
    },
  },
  // A bug is discussed, with a colleague called in by name.
  item: {
    open: at("/board?item=8", "[aria-label='New comment']"),
    async scene(hand) {
      await hand.wait(300);
      await hand.look("[aria-label='New comment']", { scale: 1.75, ms: 1100 });
      await hand.click("[aria-label='New comment']", { dy: 0.3 });
      await hand.type("Held the berth in one step, so nobody else gets it. @Ing");
      await hand.wait(350);
      await hand.click("[role=option]text=Ingrid", { then: 300 });
      await hand.type("can you try it with two windows?");
      await hand.click("text=Post comment", { then: 1500 });
      await hand.look(null, { ms: 900 });
      await hand.wait(900);
    },
  },
  // A question on one line of a change.
  review: {
    open: at("/code/booking-site/pulls/2?tab=files", "[aria-label^='Comment on line']"),
    async scene(hand) {
      await hand.wait(350);
      await hand.look("[aria-label='Comment on line 5']", { scale: 1.5, ms: 1000 });
      await hand.move("[aria-label='Comment on line 5']", { dx: 8 });
      await hand.wait(250);
      await hand.click("[aria-label='Comment on line 5']", { then: 500 });
      await hand.type("Good. Can the receipt show the discount as well?");
      await hand.click("[type=submit]", { within: "form:has(textarea)", then: 1500 });
      await hand.look(null, { ms: 900 });
      await hand.wait(900);
    },
  },
  // From the picture of the run down to the line of the log.
  pipeline: {
    open: at("/pipelines/3", "nav[aria-label=Jobs]"),
    async scene(hand) {
      await hand.wait(350);
      await hand.click("nav[aria-label=Jobs] buttontext=lint", { then: 650 });
      await hand.click("nav[aria-label=Jobs] buttontext=publish", { then: 750 });
      await hand.click("nav[aria-label=Jobs] buttontext=test", { then: 500 });
      await hand.look({ x: 560, y: 380 }, { scale: 1.42, ms: 1000 });
      await hand.click("section button[aria-expanded]text=Test the prices", { dx: 0.25, then: 1900 });
      await hand.look(null, { ms: 900 });
      await hand.wait(900);
    },
  },
  // One test passes, one fails and becomes a bug.
  test: {
    open: at("/tests/runs/1", "[aria-label=Result]"),
    async scene(hand) {
      await hand.wait(300);
      await hand.click("li buttontext=Dates are right", { then: 500 });
      await hand.look("[aria-label=Result]", { scale: 1.4, ms: 900 });
      await hand.click("[aria-label=Result] buttontext=Passed", { then: 900 });
      await hand.click("li buttontext=Pay by card", { then: 500 });
      await hand.click("[aria-label=Result] buttontext=Failed", { then: 600 });
      await hand.click("section[aria-label] textarea", { then: 200 });
      await hand.type("The card was charged, but no receipt arrived.");
      await hand.click("text=Create a bug", { then: 1700 });
      await hand.look(null, { ms: 900 });
      await hand.wait(900);
    },
  },
  // A file from Jira becomes work items, after a look at what would happen.
  import: {
    open: at("/backlog", "table"),
    async scene(hand) {
      await hand.wait(300);
      await hand.click("[aria-label='Import or export']", { then: 500 });
      await hand.click("[role=menuitem]text=Import", { then: 700 });
      const file = await hand.page.$("input[type=file][aria-label='File to import']");
      await hand.move("text=Choose a file");
      hand.note("down"); await hand.wait(80); hand.note("up");
      await file.uploadFile("clips/jira-example.csv");
      await hand.wait(1300);
      await hand.look({ x: 640, y: 400 }, { scale: 1.42, ms: 900 });
      await hand.click("text=See what would change", { then: 1900 });
      await hand.click("text=Import 6", { then: 1700 });
      await hand.look(null, { ms: 800 });
      await hand.click("text=Close", { within: "[role=dialog]", then: 1200 });
    },
  },
  // A question to the project, asked by clicking.
  query: {
    open: at("/queries", "section[aria-label=Conditions]"),
    async scene(hand) {
      await hand.wait(300);
      await hand.look({ x: 520, y: 230 }, { scale: 1.42, ms: 900 });
      await hand.click("text=Add condition", { then: 450 });
      await hand.click("section[aria-label=Conditions] [aria-label^='Field']", { last: true, then: 350 });
      await hand.type("prio");
      await hand.click("[role=option]text=Priority", { then: 450 });
      await hand.click("section[aria-label=Conditions] buttontext=Choose", { last: true, then: 400 });
      await hand.click("[role=option]text=Urgent", { then: 350 });
      await hand.click("[role=option]text=High", { then: 500 });
      await hand.key("Escape");
      await hand.look(null, { ms: 900 });
      await hand.wait(1700);
    },
  },
  // The notes of a meeting become items, each with the words that it comes from.
  notes: {
    async open(page) {
      await at("/backlog", "tbody tr")(page);
      await page.evaluate(() => fetch("/api/orgs/harbour-works/ai", { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ on: true, off: [], apps: true }) }));
      // What was added the last time this was filmed.
      await page.evaluate(async () => {
        const items = "/api/orgs/harbour-works/projects/HARB/items";
        for (const one of (await (await fetch(`${items}?limit=100`)).json()).items) if (/end up in spam|bookings of a season|prices for the winter/.test(one.title)) await fetch(`${items}/${one.number}`, { method: "DELETE" });
      });
      await page.reload({ waitUntil: "networkidle2" });
      await page.waitForSelector("tbody tr");
      await new Promise((done) => setTimeout(done, 900));
    },
    async scene(hand) {
      await hand.wait(400);
      await hand.click("buttontext=From notes", { then: 700 });
      await hand.look("[role=dialog]", { scale: 1.35, ms: 900 });
      await hand.click("[role=dialog] buttontext=Paste the notes", { then: 400 });
      await hand.type("Tuesday call:\nJonas looks at why our mails land in spam.\nThe office wants a table of all bookings before March.\nAmara asks them about winter prices.", 9);
      await hand.click("[role=dialog] buttontext=Find the items", { then: 2300 });
      await hand.move("[role=dialog] li:nth-child(2) input[maxlength]", { ms: 700 });
      await hand.wait(1300);
      await hand.click("[role=dialog] buttontext=Add these 3", { then: 1300 });
      await hand.look(null, { ms: 900 });
      await hand.wait(1700);
    },
  },
};

const wanted = process.argv.slice(2);
for (const name of wanted.length ? wanted : Object.keys(scenes)) {
  const made = await film({ name, folder: process.env.OUT ?? "public/clips", ...scenes[name] });
  console.log(`${name}: ${made.seconds.toFixed(1)} s, ${made.pictures} pictures, ${Math.round(made.size / 1024)} KB`);
}
