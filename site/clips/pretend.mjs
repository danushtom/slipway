// Plays Claude's part while a film is made, so that it needs no key and says the same each time. It
// answers what `answers.mjs` holds, in the form of the real thing, and only listens on this computer.
//   node clips/pretend.mjs            then start the app with its _AI_URL at http://127.0.0.1:4199
import { createServer } from "node:http";
import { answers } from "./answers.mjs";

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const usage = { input_tokens: 300, output_tokens: 80, cache_creation_input_tokens: 0, cache_read_input_tokens: 0 };

createServer(async (request, response) => {
  let body = "";
  for await (const piece of request) body += piece;
  if (request.method !== "POST" || !body) return response.writeHead(404).end();
  const asked = JSON.parse(body);
  const texts = asked.messages.at(-1).content.filter((part) => part.type === "text").map((part) => part.text);
  const task = texts.at(-1) ?? "";
  const material = texts.find((text) => text.startsWith("<material>")) ?? "";
  const found = answers.find((one) => one.when.test(task));
  const facts = material ? JSON.parse(material.replace(/<\/?material>/g, "")) : {};
  const answer = found ? await found.answer(facts, task) : "There is no answer for this in answers.mjs.";
  const text = typeof answer === "string" ? answer : JSON.stringify(answer);

  response.writeHead(200, { "Content-Type": "text/event-stream" });
  const send = (event) => response.write(`event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`);
  send({ type: "message_start", message: { id: "msg_1", type: "message", role: "assistant", model: asked.model, content: [], stop_reason: null, stop_sequence: null, usage, container: null, context_management: null, diagnostics: null, stop_details: null } });
  await wait(900);
  send({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } });
  for (const word of text.match(/\S+\s*|\s+/g) ?? []) {
    send({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: word } });
    if (typeof answer === "string") await wait(22);
  }
  send({ type: "content_block_stop", index: 0 });
  send({ type: "message_delta", delta: { stop_reason: "end_turn", stop_sequence: null }, usage });
  send({ type: "message_stop" });
  response.end();
}).listen(4199, "127.0.0.1", () => console.log("Ready on 4199"));
