import { useMemo } from "react";
import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
import type { Components } from "react-markdown";
import { Link } from "react-router";
import remarkGfm from "remark-gfm";
import type { ProjectPath, User } from "./api";
import { splitPath } from "./api";
import { cn } from "./lib/utils";
import { splitMentions } from "./mentions";

interface Node {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown>;
  children?: Node[];
}

/** Turns "WEB-12" into a link to the item and "@Their Name" into a highlight. */
function enrich(key: string, people: Pick<User, "id" | "name">[]) {
  const item = new RegExp(`(?<![\\w-])${key}-(\\d+)(?![\\w-])`, "g");
  const pieces = (text: string): Node[] =>
    splitMentions(text, people).flatMap((piece): Node[] => {
      if (piece.person) return [{ type: "element", tagName: "mark", properties: {}, children: [{ type: "text", value: piece.text }] }];
      const found: Node[] = [];
      let end = 0;
      for (const match of piece.text.matchAll(item)) {
        found.push({ type: "text", value: piece.text.slice(end, match.index) });
        found.push({ type: "element", tagName: "a", properties: { href: `?item=${match[1]}` }, children: [{ type: "text", value: match[0] }] });
        end = match.index + match[0].length;
      }
      found.push({ type: "text", value: piece.text.slice(end) });
      return found.filter((node) => node.value !== "");
    });
  const visit = (node: Node) => {
    if (node.tagName === "a" || node.tagName === "code") return;
    node.children = node.children?.flatMap((child) => (child.type === "text" ? pieces(child.value ?? "") : (visit(child), [child])));
  };
  return () => visit;
}

/** Shows Markdown. HTML inside it is shown as text, so nothing in it can do harm. */
export function Markdown(props: {
  children: string;
  path: ProjectPath;
  people?: Pick<User, "id" | "name">[];
  /** Where links and pictures without a full address lead. */
  resolve?: (target: string, isImage: boolean) => string;
  className?: string;
}) {
  const { path, people, resolve } = props;
  const plugins = useMemo(() => [enrich(splitPath(path).key, people ?? [])], [path, people]);
  const components = useMemo<Components>(() => ({
    a: ({ href = "", children }) =>
      /^[a-z]+:/i.test(href)
        ? <a href={href} target="_blank" rel="noreferrer">{children}</a>
        : <Link to={href}>{children}</Link>,
    // The whole table scrolls sideways when it does not fit.
    table: ({ children }) => <div className="overflow-x-auto"><table>{children}</table></div>,
  }), []);
  return (
    <div className={cn("markdown break-words", props.className)}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]} rehypePlugins={plugins} components={components}
        urlTransform={(url, name) => {
          const safe = defaultUrlTransform(url);
          return resolve && safe && !/^([a-z]+:|[/?#])/i.test(safe) ? resolve(safe, name === "src") : safe;
        }}
      >
        {props.children}
      </ReactMarkdown>
    </div>
  );
}
