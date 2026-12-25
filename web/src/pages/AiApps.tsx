import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BotIcon, MessageSquareQuoteIcon } from "lucide-react";
import { useState } from "react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { aiApi } from "../aiApi";
import type { Connection } from "../aiApi";
import type { User } from "../api";
import { CopyField } from "../CopyField";
import { formatAgo } from "../dates";
import { useGlide, useTitle } from "../hooks";
import { LineSkeletons, ListSkeletons } from "../loading";
import { changeNow } from "../pending";
import { TokensDialog } from "../TokensDialog";
import { ConfirmButton, Empty, ErrorText, PageHead } from "../ui";
import { useServerSettings } from "./SignIn";
import { TopBar } from "./TopBar";

const EXAMPLES = [
  "What is left in the current sprint, and who has too much on their plate?",
  "Turn these meeting notes into stories with tasks under them.",
  "Read WEB-12 and its pull request. Is anything missing?",
  "The last pipeline failed. Why, and who should fix it?",
  "Write test cases for the booking page and add them.",
];

/** How to connect each app. */
function guides(address: string): { id: string; label: string; steps: ReactNode[] }[] {
  return [
    {
      id: "code", label: "Claude Code", steps: [
        <>Run this in a terminal:<CopyField label="command for Claude Code" value={`claude mcp add --transport http slipway ${address}`} /></>,
        <>In Claude Code, type <code className="rounded bg-muted px-1">/mcp</code>, choose slipway and sign in. This page opens and asks you whether that is fine.</>,
      ],
    },
    {
      id: "claude", label: "Claude", steps: [
        <>On claude.ai or in the desktop app, open Settings, then Connectors, and choose to add a custom one.</>,
        <>Give it this address:<CopyField label="address for Claude" value={address} /></>,
        <>Choose Connect and sign in here.</>,
      ],
    },
    {
      id: "cursor", label: "Cursor", steps: [
        <>Add this to <code className="rounded bg-muted px-1">.cursor/mcp.json</code> in your project, or in your home folder for all of them:<CopyField label="settings for Cursor" value={`{ "mcpServers": { "slipway": { "url": "${address}" } } }`} /></>,
        <>Open Cursor's settings for MCP and choose to sign in to slipway.</>,
      ],
    },
    {
      id: "vscode", label: "VS Code", steps: [
        <>Add this to <code className="rounded bg-muted px-1">.vscode/mcp.json</code>:<CopyField label="settings for VS Code" value={`{ "servers": { "slipway": { "type": "http", "url": "${address}" } } }`} /></>,
        <>Start the server from that file and sign in when VS Code asks.</>,
      ],
    },
    {
      id: "other", label: "Something else", steps: [
        <>Any app that can use an MCP server over HTTP works. Give it this address:<CopyField label="address" value={address} /></>,
        <>If it can't sign in here by itself, send an access token along with every request, as <code className="rounded bg-muted px-1">Authorization: Bearer</code> and the token.</>,
      ],
    },
  ];
}

export function AiApps({ me }: { me: User }) {
  const client = useQueryClient();
  const queryKey = ["connections"];
  const list = useGlide<HTMLUListElement>();
  const settings = useServerSettings();
  const [app, setApp] = useState("code");
  const [tokens, setTokens] = useState(false);
  // Looks again when the person comes back from connecting one.
  const connections = useQuery({ queryKey, queryFn: aiApi.connections, refetchOnWindowFocus: "always" });
  const disconnect = useMutation({
    mutationFn: aiApi.disconnect,
    onMutate: (id) => changeNow<Connection[]>(client, queryKey, (all) => all.filter((c) => c.id !== id)),
    onError: (error, _id, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  useTitle("AI apps");
  const address = settings.data?.mcp;
  const all = address ? guides(address) : [];
  const guide = all.find((g) => g.id === app);
  const local = address && /^http:\/\/(localhost|127\.|\[::1\])/.test(address);
  return (
    <>
      <TopBar me={me} />
      <main id="main" tabIndex={-1} className="w-full animate-in px-4 py-6 text-sm duration-200 outline-none fade-in-0">
        <PageHead title="AI apps" />
        <p className="mb-6 max-w-3xl text-muted-foreground">Connect Claude or another AI app, and it can work in Slipway for you: find and change items, plan sprints, read code and pull requests, look into pipelines, and write docs and tests. It can do what you can do, and nothing more.</p>
        <div className="grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
          <section aria-label="Connect an app" className="min-w-0 rounded-lg border bg-card p-4 shadow-xs">
            <h2 className="mb-3 text-base font-medium">Connect an app</h2>
            {!guide ? <LineSkeletons count={4} /> : (
              <>
                <div role="tablist" aria-label="App" className="mb-4 flex flex-wrap gap-1.5">
                  {all.map((g) => <Button key={g.id} role="tab" size="sm" variant={g.id === app ? "default" : "outline"} aria-selected={g.id === app} onClick={() => setApp(g.id)}>{g.label}</Button>)}
                </div>
                <ol key={app} className="grid animate-in gap-4 duration-200 fade-in-0 slide-in-from-bottom-1">
                  {guide.steps.map((step, i) => (
                    <li key={i} className="grid grid-cols-[1.5rem_minmax(0,1fr)] gap-2">
                      <span className="grid size-6 place-items-center rounded-full bg-primary/10 text-xs font-medium text-primary">{i + 1}</span>
                      <div className="min-w-0 space-y-2 pt-0.5">{step}</div>
                    </li>
                  ))}
                </ol>
                {app === "other" && <Button variant="outline" size="sm" className="mt-4" onClick={() => setTokens(true)}>Make an access token</Button>}
                {local && <p className="mt-4 rounded-lg border border-amber-300 bg-amber-50 p-3 text-amber-950">This Slipway runs on your own computer, so only apps on the same computer can reach it. {app === "claude" && "claude.ai can't. "}Once it is on a server with an https address, apps anywhere can.</p>}
              </>
            )}
          </section>
          <section aria-label="Things to ask" className="min-w-0">
            <h2 className="mb-3 text-base font-medium">Things to ask it</h2>
            <ul className="grid gap-2">
              {EXAMPLES.map((example) => <li key={example} className="flex gap-2.5 rounded-lg border bg-card px-3 py-2.5 shadow-xs transition-shadow hover:shadow-md"><MessageSquareQuoteIcon className="mt-0.5 size-4 shrink-0 text-primary" aria-hidden="true" /> {example}</li>)}
            </ul>
          </section>
        </div>
        <section aria-label="Connected apps" className="mt-8">
          <h2 className="mb-3 text-base font-medium">Connected apps</h2>
          {connections.isPending && <ListSkeletons count={2} />}
          {connections.isError && !connections.data && <ErrorText>{connections.error.message}</ErrorText>}
          {connections.data?.length === 0 && <Empty>No app is connected yet. Apps that use an access token are listed under Access tokens in your account menu.</Empty>}
          <ul ref={list} className="divide-y overflow-hidden rounded-lg border bg-card shadow-xs empty:hidden">
            {connections.data?.map((c) => (
              <li key={c.id} className="flex flex-wrap items-center gap-3 bg-card px-4 py-3">
                <span className="grid size-9 place-items-center rounded-full bg-primary/10 text-primary"><BotIcon className="size-4" aria-hidden="true" /></span>
                <span className="grid min-w-48 flex-1">
                  <span className="font-medium break-words">{c.name}</span>
                  <span className="text-muted-foreground">{c.can_write ? "Reads and changes things" : "Only reads"}, connected {formatAgo(c.created_at)}, {c.last_used_at ? `last used ${formatAgo(c.last_used_at)}` : "not used yet"}</span>
                </span>
                <ConfirmButton label="Disconnect" title={`Disconnect ${c.name}?`} action="Disconnect" description="It loses access at once. What it did stays as it is. You can connect it again later." onConfirm={() => disconnect.mutate(c.id)} />
              </li>
            ))}
          </ul>
        </section>
        {tokens && <TokensDialog onClose={() => setTokens(false)} />}
      </main>
    </>
  );
}
