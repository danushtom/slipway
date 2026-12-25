import { useQuery } from "@tanstack/react-query";

/** Colouring a very large file would hold up the page. */
const MAX_COLOURED = 200_000;

const LANGUAGES: Record<string, string> = {
  bash: "bash", c: "c", cc: "cpp", cjs: "javascript", cpp: "cpp", cs: "csharp", css: "css", go: "go", h: "c", hpp: "cpp", htm: "xml", html: "xml",
  ini: "ini", java: "java", js: "javascript", json: "json", jsx: "javascript", kt: "kotlin", less: "less", lua: "lua", md: "markdown", mjs: "javascript",
  php: "php", pl: "perl", py: "python", r: "r", rb: "ruby", rs: "rust", scss: "scss", sh: "bash", sql: "sql", svg: "xml", swift: "swift", toml: "ini",
  ts: "typescript", tsx: "typescript", vb: "vbnet", vue: "xml", xml: "xml", yaml: "yaml", yml: "yaml",
};

export function languageOf(name: string) {
  const file = name.split("/").at(-1)!.toLowerCase();
  if (file === "makefile") return "makefile";
  return LANGUAGES[file.split(".").at(-1)!];
}

/** The text of a file with line numbers. Colours arrive a moment later, with the part of
 *  the app that knows about languages. */
export function CodeText({ text, name }: { text: string; name: string }) {
  const language = text.length <= MAX_COLOURED ? languageOf(name) : undefined;
  const coloured = useQuery({
    queryKey: ["coloured", language, text],
    queryFn: async () => {
      const { default: highlighter } = await import("highlight.js/lib/common");
      return highlighter.highlight(text, { language: language!, ignoreIllegals: true }).value;
    },
    enabled: language !== undefined,
    staleTime: Infinity,
    gcTime: 60_000,
  });
  const lines = text.replace(/\n$/, "").split("\n").length;
  const body = "py-3 font-mono text-xs leading-5";
  return (
    <div className="flex overflow-x-auto">
      <pre aria-hidden="true" className={`${body} sticky left-0 border-r bg-card px-3 text-right text-muted-foreground select-none`}>
        {Array.from({ length: lines }, (_, i) => i + 1).join("\n")}
      </pre>
      {coloured.data === undefined
        ? <pre className={`${body} px-4`}><code>{text}</code></pre>
        // The highlighter escapes everything it is given, and adds nothing but <span> tags.
        : <pre className={`${body} px-4`}><code dangerouslySetInnerHTML={{ __html: coloured.data }} /></pre>}
    </div>
  );
}
