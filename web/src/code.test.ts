import { describe, expect, it } from "vitest";
import { branchFor, isCurrent, numbered, threadsOf } from "./code";
import type { FileDiff, PullComment } from "./code";
import { languageOf } from "./CodeText";
import { follow } from "./pages/code/Files";

const hunk = { old_start: 10, new_start: 12, lines: [" a", "-b", "+c", "+d", " e", "\\ No newline at end of file"] };

describe("diffs", () => {
  it("numbers the lines of both versions", () => {
    expect(numbered(hunk).slice(0, 5).map((l) => [l.old, l.new])).toEqual([[10, 12], [11, null], [null, 13], [null, 14], [12, 15]]);
  });

  it("knows whether a commented line is still there", () => {
    const files: FileDiff[] = [{ path: "x.ts", old_path: null, status: "changed", binary: false, additions: 2, deletions: 1, hunks: [hunk] }];
    expect(isCurrent({ path: "x.ts", old: false, line: 13, text: "c" }, files)).toBe(true);
    expect(isCurrent({ path: "x.ts", old: true, line: 11, text: "b" }, files)).toBe(true);
    expect(isCurrent({ path: "x.ts", old: false, line: 13, text: "changed" }, files)).toBe(false);
    expect(isCurrent({ path: "y.ts", old: false, line: 13, text: "c" }, files)).toBe(false);
  });
});

it("puts answers under the comment they answer", () => {
  const comment = (id: string, parent: string | null) => ({ id, parent }) as PullComment;
  const threads = threadsOf([comment("1", null), comment("2", null), comment("3", "1"), comment("4", "gone")]);
  expect(threads.map((t) => [t.root.id, t.answers.map((a) => a.id)])).toEqual([["1", ["3"]], ["2", []]]);
});

it("suggests branch names that Git accepts", () => {
  expect(branchFor("WEB", 12, "Fix the log-in: Zoë's report!")).toBe("web-12-fix-the-log-in-zoe-s-report");
  expect(branchFor("WEB", 3, "修理")).toBe("web-3");
  expect(branchFor("WEB", 3, "a".repeat(80))).toHaveLength(46);
});

it("follows links inside a repository", () => {
  expect(follow("docs/guide/start.md", "../images/a%20b.png")).toBe("docs/images/a b.png");
  expect(follow("README.md", "./src/app.ts#L3")).toBe("src/app.ts");
  expect(follow("README.md", "../../../etc/passwd")).toBe("etc/passwd");
});

it("knows languages by the name of the file", () => {
  expect([languageOf("src/app.TSX"), languageOf("Makefile"), languageOf("notes")]).toEqual(["typescript", "makefile", undefined]);
});
