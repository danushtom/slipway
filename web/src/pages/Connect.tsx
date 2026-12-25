import { useMutation, useQuery } from "@tanstack/react-query";
import { ArrowRightLeftIcon, BotIcon, LaptopIcon, ShieldCheckIcon } from "lucide-react";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { aiApi } from "../aiApi";
import type { User } from "../api";
import { useTitle } from "../hooks";
import { LineSkeletons } from "../loading";
import { ErrorText, Person } from "../ui";
import { Front } from "./SignIn";

const ACCESS = [
  { write: true, title: "Read and change things", about: "It can also make and change items, comments, pages and pull requests." },
  { write: false, title: "Only read", about: "It can look things up, but changes nothing." },
];

/** Asks whether an AI app may act for the person. The app sent them here. */
export function Connect({ me }: { me: User }) {
  const [params] = useSearchParams();
  const request = Object.fromEntries(params);
  const [write, setWrite] = useState<boolean | null>(null);
  const question = useQuery({ queryKey: ["connect", request], queryFn: () => aiApi.ask(request), retry: false, staleTime: Infinity });
  const decide = useMutation({
    mutationFn: (allow: boolean) => aiApi.decide({ request, allow, can_write: write ?? question.data!.wants_write }),
    // Back to the app, wherever that is.
    onSuccess: ({ to }) => window.location.assign(to),
  });
  const data = question.data;
  useTitle(data ? `Connect ${data.app}` : "Connect an app");

  if (question.isPending) return <Front title="Connect an app"><LineSkeletons count={4} /></Front>;
  if (!data) {
    return (
      <Front title="This app can't be connected">
        <div className="grid justify-items-center gap-4 text-center text-sm">
          <ErrorText>{question.error.message}</ErrorText>
          <p className="text-muted-foreground">Nothing was shared with it. Try to connect it again from the app.</p>
          <Button asChild variant="outline"><Link to="/">Go to your projects</Link></Button>
        </div>
      </Front>
    );
  }
  const chosen = data.wants_write && (write ?? true);
  const busy = decide.isPending || decide.isSuccess;
  return (
    <Front title={`Connect ${data.app} to Slipway?`}>
      <div className="grid gap-5 text-sm">
        <div aria-hidden="true" className="flex items-center justify-center gap-3">
          <span className="grid size-10 place-items-center rounded-full bg-muted"><BotIcon className="size-5" /></span>
          <ArrowRightLeftIcon className="size-4 text-muted-foreground" />
          <Person person={me} size="lg" />
        </div>
        <p className="text-center text-muted-foreground">It will act as <span className="font-medium text-foreground">{me.name}</span> ({me.email}), and can open what you can open. Others see what it does under your name.</p>
        {data.wants_write && (
          <div role="radiogroup" aria-label="What it may do" className="grid gap-2">
            {ACCESS.map((access) => (
              <button
                key={access.title} type="button" role="radio" aria-checked={chosen === access.write} onClick={() => setWrite(access.write)}
                className={cn("grid gap-0.5 rounded-lg border p-3 text-left transition duration-150 outline-none hover:border-primary/50 focus-visible:ring-3 focus-visible:ring-ring/50 active:scale-[0.99]", chosen === access.write && "border-primary bg-primary/5")}
              >
                <span className="font-medium">{access.title}</span><span className="text-muted-foreground">{access.about}</span>
              </button>
            ))}
          </div>
        )}
        <p className={cn("flex gap-2.5 rounded-lg border p-3", data.own_computer && "border-amber-300 bg-amber-50 text-amber-950")}>
          {data.own_computer ? <LaptopIcon className="mt-0.5 size-4 shrink-0" aria-hidden="true" /> : <ShieldCheckIcon className="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />}
          <span className="min-w-0 break-words">
            {data.own_computer
              ? <>This is a program on your own computer, at <span className="font-medium">{data.goes_to}</span>. Any program can call itself {data.app}, so only go on if you just started this yourself.</>
              : <>You go back to <span className="font-medium">{data.goes_to}</span> afterwards. Only go on if you know that address and just came from there.</>}
          </span>
        </p>
        {decide.isError && <ErrorText>{decide.error.message}</ErrorText>}
        <div className="grid gap-2">
          <Button size="lg" pending={busy && decide.variables} disabled={busy} onClick={() => decide.mutate(true)}>Connect {data.app}</Button>
          <Button size="lg" variant="ghost" disabled={busy} onClick={() => decide.mutate(false)}>Don't connect</Button>
        </div>
        <p className="text-center text-xs text-muted-foreground">You can disconnect it at any time under AI apps in your account menu.</p>
      </div>
    </Front>
  );
}
