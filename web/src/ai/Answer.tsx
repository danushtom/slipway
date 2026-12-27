import type { ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import { Link } from "react-router";
import remarkGfm from "remark-gfm";
import { cn } from "../lib/utils";

/** Only pages of this app are links. An address elsewhere could have been put into a note by
 *  somebody who wants people to go there, so it is shown and does nothing. */
function Go({ href, children }: { href?: string; children?: ReactNode }) {
  const inside = href?.startsWith("/o/") && !href.startsWith("//");
  if (inside) return <Link to={href!}>{children}</Link>;
  return <span title={href}>{children}</span>;
}

/** What the AI wrote: with lists, tables and links into the app, and without pictures. */
export function Answer({ children, className }: { children: string; className?: string }) {
  return (
    <div className={cn("markdown min-w-0 leading-relaxed break-words [&_table]:block [&_table]:overflow-x-auto", className)}>
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={{ h1: "h3", h2: "h3", a: ({ href, children: text }) => <Go href={href}>{text}</Go>, img: ({ alt }) => <span>{alt}</span> }}>{children}</ReactMarkdown>
    </div>
  );
}
