import type { User } from "./api";

export interface Piece {
  text: string;
  /** The person named here, if any. */
  person?: Pick<User, "id" | "name">;
}

/** Cuts a text where it names someone as "@Their Name". The longest name wins, so "@Ann Lee"
 *  is not taken for Ann. */
export function splitMentions(text: string, people: Pick<User, "id" | "name">[]): Piece[] {
  const byLength = people.toSorted((a, b) => b.name.length - a.name.length);
  const pieces: Piece[] = [];
  let plain = "";
  for (let i = 0; i < text.length; ) {
    const person = text[i] === "@" ? byLength.find((p) => text.startsWith(p.name, i + 1)) : undefined;
    if (!person) {
      plain += text[i++];
      continue;
    }
    if (plain) pieces.push({ text: plain });
    plain = "";
    pieces.push({ text: `@${person.name}`, person });
    i += person.name.length + 1;
  }
  if (plain) pieces.push({ text: plain });
  return pieces;
}

export function mentionedIn(text: string, people: Pick<User, "id" | "name">[]): string[] {
  return [...new Set(splitMentions(text, people).flatMap((p) => (p.person ? [p.person.id] : [])))];
}

/** The name being typed after an "@" just before the cursor, or null. */
export function mentionAt(text: string, cursor: number): string | null {
  return /(?:^|\s)@([^\s@][^@\n]{0,30}|)$/.exec(text.slice(0, cursor))?.[1] ?? null;
}
