// What the assistant is about to send, in a form that people can check before they say yes.

const isThing = (one: unknown): one is Record<string, unknown> => !!one && typeof one === "object" && !Array.isArray(one);
const isEmpty = (one: unknown) => one === null || one === undefined || one === "" || (Array.isArray(one) && one.length === 0) || (isThing(one) && Object.keys(one).length === 0);
const label = (name: string) => name.replaceAll("_", " ");

function word(value: unknown): string {
  if (typeof value === "boolean") return value ? "Yes" : "No";
  const text = String(value);
  // Choices such as purchase_order are words to the server.
  if (/^[a-z]+(_[a-z]+)+$/.test(text)) return label(text);
  if (/^\d{4}-\d{2}-\d{2}$/.test(text)) return new Date(`${text}T12:00`).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "long", year: "numeric" });
  return text;
}

/** The first of these says what a thing is, so it needs no label. */
const HEADS = ["title", "name", "text", "action", "item", "key"];

/** One thing: what it is, then the rest of it, and lists below. Nothing that is sent is left out but
 *  what is empty. */
function thing(one: Record<string, unknown>, indent: string): string {
  const head = HEADS.find((name) => typeof one[name] === "string" && one[name] !== "");
  const rest = Object.entries(one).filter(([name, value]) => name !== head && !isEmpty(value));
  const small = rest.filter(([, value]) => typeof value !== "object").map(([name, value]) => (typeof value === "boolean" ? `${value ? "" : "not "}${label(name)}` : `${label(name)}: ${word(value)}`));
  const large = rest.filter(([, value]) => typeof value === "object").map(([name, value]) => `\n${indent}${label(name)}: ${lines(value, `${indent}   `)}`);
  const says = small.join(", ");
  return `${head ? word(one[head]) : says}${head && says ? ` (${says})` : ""}${large.join("")}`;
}

function lines(value: unknown, indent: string): string {
  if (isThing(value)) return thing(value, indent);
  if (!Array.isArray(value)) return word(value);
  if (!value.some((one) => typeof one === "object")) return value.map(word).join(", ");
  return value.map((one, i) => `${indent || i ? "\n" : ""}${indent}${indent ? "–" : `${i + 1}.`} ${lines(one, `${indent}   `)}`).join("");
}

/** Lists come as JSON. Line by line they can be read. */
export function readable(value: string): string {
  if (value === "true" || value === "false") return word(value === "true");
  if (!/^[[{]/.test(value)) return word(value);
  try {
    return lines(JSON.parse(value), "");
  } catch {
    return value;
  }
}
