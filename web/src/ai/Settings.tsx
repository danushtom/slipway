import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { CopyField } from "../CopyField";
import { LineSkeletons } from "../loading";
import { changeNow } from "../pending";
import { Panel, Tick } from "../ui";
import { NAME, PLACE } from "./about";
import { aiApi, useAi } from "./api";
import type { AiState } from "./api";

/** Where admins decide about AI: whether, which parts, and whether apps from outside may come in. */
export function AiSettings({ org }: { org: string }) {
  const { state } = useAi(org);
  const client = useQueryClient();
  const key = ["ai", org];
  const change = useMutation({
    mutationFn: (next: AiState) => aiApi.change(org, { on: next.on, apps: next.apps, off: next.parts.filter((part) => !part.on).map((part) => part.key) }),
    scope: { id: `ai-${org}` },
    onMutate: (next) => changeNow<AiState>(client, key, () => next),
    onSuccess: (saved) => client.setQueryData(key, saved),
    onError: (error, _next, undo) => { undo?.(); toast.error(error.message); },
  });
  if (!state) return <LineSkeletons count={5} />;
  const set = (more: Partial<AiState>) => change.mutate({ ...state, ...more });
  const share = state.most ? Math.min(100, (state.used / state.most) * 100) : 0;
  return (
    <div className="grid items-start gap-4 xl:grid-cols-2">
      <Panel title="AI in this app">
        {!state.ready && <p className="rounded-lg border border-amber-300 bg-amber-50 p-3 text-amber-950">AI is not set up on this server yet. Whoever runs it adds a key, and then you can turn it on here.</p>}
        <Tick label={`Use AI in this ${PLACE}`} hint={`What people ask, and what has to be looked up for the answer, is sent to Anthropic, the maker of the AI model Claude. It is used for the answer and not to train models. Everyone only gets to see what they can open anyway.`} checked={state.on} disabled={!state.can_change || !state.ready} onChange={(on) => set({ on })} />
        <fieldset disabled={!state.can_change || !state.on || !state.ready} className="mt-4 grid gap-3 border-t pt-4 transition-opacity disabled:opacity-50">
          <legend className="sr-only">Parts</legend>
          {state.parts.map((part) => <Tick key={part.key} label={part.name} hint={part.about} checked={part.on} onChange={(on) => set({ parts: state.parts.map((one) => (one.key === part.key ? { ...one, on } : one)) })} />)}
        </fieldset>
      </Panel>
      <div className="grid gap-4">
        <Panel title="This month">
          <div>
            <p className="flex items-baseline justify-between gap-3"><span><b className="text-xl font-semibold tabular-nums">{state.used}</b> of {state.most} answers used</span><span className="text-muted-foreground">New ones on the 1st</span></p>
            <div aria-hidden="true" className="mt-2 h-2 overflow-hidden rounded-full bg-muted"><div className="h-full rounded-full bg-primary transition-[width] duration-700" style={{ width: `${share}%` }} /></div>
          </div>
          <p className="text-muted-foreground">Everyone shares them. A question to the assistant is one answer, however much it has to look up, and so is each draft.</p>
        </Panel>
        <Panel title="AI apps from outside">
          <Tick label="People may connect their own AI apps" hint={`Such as Claude or ChatGPT, over MCP. An app then works in ${NAME} as the person who connected it, with the same access. What it reads goes to the company behind that app, so allow it only if that is fine with you.`} checked={state.apps} disabled={!state.can_change} onChange={(apps) => set({ apps })} />
          {state.apps && <div className="mt-3 grid animate-in gap-1.5 duration-200 fade-in-0"><p className="text-muted-foreground">Address to give to the app. Each person finds the steps in their account, under AI apps.</p><CopyField label="address for AI apps" value={state.address} /></div>}
        </Panel>
      </div>
    </div>
  );
}
