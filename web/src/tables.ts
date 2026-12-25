/** A table from a file. The first row that says anything names the columns. */
export interface Table {
  head: string[];
  rows: {
    /** Where it is in the file, counting as a spreadsheet does. */
    line: number;
    cells: string[];
  }[];
}

/** Whether a spreadsheet would run a text as a formula. The server puts an apostrophe in
 *  front of such a text, which comes off again here. */
const isFormula = (text: string) => /^[=+\-@\t\r]/.test(text) && !Number.isFinite(Number(text));
const plainCell = (cell: string) => (cell.startsWith("'") && (isFormula(cell.slice(1)) || (cell[1] === "'" && isFormula(cell.slice(2)))) ? cell.slice(1) : cell);

function rowsOf(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  const source = text.replace(/^\uFEFF/, "");
  // Some versions of Excel write semicolons instead, and copying from a sheet gives tabs.
  const first = source.slice(0, source.search(/\r|\n|$/));
  const count = (c: string) => first.split(c).length;
  const comma = [";", "\t"].find((c) => count(c) > count(",")) ?? ",";
  for (let i = 0; i < source.length; i++) {
    const c = source[i]!;
    if (quoted) {
      if (c !== '"') cell += c;
      else if (source[i + 1] === '"') { cell += '"'; i++; }
      else quoted = false;
    } else if (c === '"' && cell === "") quoted = true;
    else if (c === comma) { row.push(cell); cell = ""; }
    else if (c === "\n" || c === "\r") {
      if (c === "\r" && source[i + 1] === "\n") i++;
      rows.push([...row, cell]);
      row = [];
      cell = "";
    } else cell += c;
  }
  rows.push([...row, cell]);
  return rows;
}

/** Reads comma-separated values, as spreadsheets and other tools write them. */
export const parseCsv = (text: string) => rowsOf(text).filter((row) => row.length > 1 || row[0] !== "");

export function readTable(text: string): Table {
  const [head, ...rows] = rowsOf(text)
    .map((cells, i) => ({ line: i + 1, cells: cells.map(plainCell) }))
    .filter(({ cells }) => cells.some((cell) => cell.trim() !== ""));
  if (!head || rows.length === 0) throw new Error("There is nothing in this file. The first row should name the columns, with one row for each item below it.");
  return { head: head.cells.map((name) => name.trim()), rows };
}

/** One line of a table, for a file that is made right here. */
export const csvLine = (cells: string[]) =>
  `${cells.map((cell) => (isFormula(cell) ? `'${cell}` : cell)).map((cell) => (/[",;\r\n]/.test(cell) ? `"${cell.replaceAll('"', '""')}"` : cell)).join(",")}\r\n`;

/** Something a column can hold. */
export interface Target {
  id: string;
  label: string;
  /** Other names that files use for it, in lower case. */
  names?: string[];
}

const same = (name: string) => name.toLowerCase().replace(/\([^)]*\)/g, "").replace(/[^\p{L}\p{N}]+/gu, "");

/** Guesses what each column holds. Every target is used once at most. */
export function guessColumns(head: string[], targets: Target[]): (string | null)[] {
  const used = new Set<string>();
  const pick = (name: string, fits: (target: Target, name: string) => boolean) => {
    const found = targets.find((target) => !used.has(target.id) && fits(target, name));
    if (found) used.add(found.id);
    return found?.id ?? null;
  };
  // Exact names first, so that "Title" is not taken by a column called "Summary" before it.
  const exact = head.map((name) => pick(name, (target) => target.label.toLowerCase() === name.trim().toLowerCase()));
  return head.map((name, i) => exact[i] ?? (same(name) ? pick(name, (target) => [target.label, ...(target.names ?? [])].some((other) => same(other) === same(name))) : null));
}

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/** Reads dates such as "2024-03-01 10:00", "01/Mar/24 10:00 AM" and "3/1/2024 10:00:00 AM". */
export function readDate(text: string): string | null {
  const value = text.trim();
  const jira = /^(\d{1,2})[/-]([A-Za-z]{3})[/-](\d{2,4})(?:\s+(\d{1,2}):(\d{2})(?:\s*([AP])M)?)?/i.exec(value);
  let date: Date;
  if (jira) {
    const [, day, month, year, hour = "0", minute = "0", half] = jira;
    const at = MONTHS.indexOf(month!.toLowerCase());
    if (at < 0) return null;
    const hours = half ? (Number(hour) % 12) + (half.toUpperCase() === "P" ? 12 : 0) : Number(hour);
    date = new Date(Number(year) + (year!.length === 2 ? 2000 : 0), at, Number(day), hours, Number(minute));
  } else date = new Date(value);
  return value && !Number.isNaN(date.getTime()) ? date.toISOString() : null;
}

const NUMERIC = /^(\d{1,2})[./-](\d{1,2})[./-](\d{4})\b/;
const iso = (year: number, month: number, day: number) => {
  const date = new Date(Date.UTC(year, month - 1, day));
  return date.getUTCMonth() === month - 1 && date.getUTCDate() === day ? date.toISOString().slice(0, 10) : null;
};

/** Makes a reader for days in one column. Excel writes them as the computer is set, so
 *  "3/4/2026" can be in March or April. Another day in the column can tell, such as
 *  "25/4/2026". If none does, it is read the way this computer writes days. */
export function dayReader(column: string[]): (text: string) => string | null {
  const parts = column.map((text) => NUMERIC.exec(text.trim())).filter((found) => found !== null);
  const here = new Intl.DateTimeFormat().formatToParts(new Date()).filter((p) => p.type === "day" || p.type === "month");
  const dayFirst = parts.some((p) => Number(p[1]) > 12) || (!parts.some((p) => Number(p[2]) > 12) && here[0]?.type === "day");
  return (text) => {
    const value = text.trim();
    const whole = /^(\d{4})-(\d{1,2})-(\d{1,2})\b/.exec(value);
    if (whole) return iso(Number(whole[1]), Number(whole[2]), Number(whole[3]));
    const found = NUMERIC.exec(value);
    if (found) return iso(Number(found[3]), Number(found[dayFirst ? 2 : 1]), Number(found[dayFirst ? 1 : 2]));
    const moment = readDate(value);
    if (!moment) return null;
    const date = new Date(moment);
    return iso(date.getFullYear(), date.getMonth() + 1, date.getDate());
  };
}

/** Reads "2.5", and "2,5" as many countries write it. */
export function readNumber(text: string): number | null {
  const value = text.trim().replace(/^(-?\d+),(\d+)$/, "$1.$2");
  return value !== "" && Number.isFinite(Number(value)) ? Number(value) : null;
}
