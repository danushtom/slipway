import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent, ReactNode } from "react";
import { Link, useLocation, useSearchParams } from "react-router";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import { useTitle } from "../hooks";
import { ErrorText, Field } from "../ui";
import { AgreeBox } from "./Agree";

export function useServerSettings() {
  return useQuery({ queryKey: ["settings"], queryFn: api.settings, staleTime: 5 * 60_000 });
}

/** A small page in the middle of the screen, for before anyone is signed in. */
export function Front({ title, children }: { title: string; children: ReactNode }) {
  const legal = useServerSettings().data?.legal;
  const link = "rounded-sm underline-offset-2 hover:text-foreground hover:underline";
  return (
    <main className="grid min-h-dvh grid-rows-[1fr_auto] place-items-center gap-6 p-4">
      <div className="grid w-full max-w-sm animate-in gap-6 duration-300 fade-in-0 slide-in-from-bottom-2">
        <div className="grid justify-items-center gap-3 text-center">
          <img src="/mark.svg" alt="" className="size-9" />
          <h1 className="text-xl font-semibold">{title}</h1>
        </div>
        {children}
      </div>
      <footer className="flex flex-wrap justify-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
        {legal && <><Link className={link} to="/legal/terms">Terms</Link><Link className={link} to="/legal/privacy">Privacy</Link><Link className={link} to="/legal/contact">Contact</Link></>}
        <Link className={link} to="/legal/licences">Open source</Link>
      </footer>
    </main>
  );
}

const SSO_PROBLEMS: Record<string, string> = {
  refused: "That sign-in was not accepted. Use an account whose email address is confirmed, or ask for an invitation.",
  failed: "The other service could not be reached. Try again in a moment.",
};

/** With an invitation it says who it is from, and starts at creating an account. */
export function SignIn({ invitation: token }: { invitation?: string }) {
  const settings = useServerSettings().data;
  const invitation = useQuery({ queryKey: ["invitation", token], queryFn: () => api.invitation(token!), enabled: !!token });
  const client = useQueryClient();
  const { pathname, search } = useLocation();
  const [params] = useSearchParams();
  const [mode, setMode] = useState<"in" | "up" | "forgot">(token ? "up" : "in");
  const joining = mode === "up";
  useTitle(joining ? "Create account" : "Sign in");
  const submit = useMutation({
    mutationFn: (body: { name: string; email: string; password: string }) =>
      joining ? api.signUp({ ...body, invitation: token, agreed: settings?.legal?.date }) : api.signIn({ email: body.email, password: body.password }),
    onSuccess: (user) => client.setQueryData(["me"], user),
  });

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const read = (name: string) => String(form.get(name) ?? "");
    submit.mutate({ name: read("name"), email: read("email"), password: read("password") });
  }
  function change(next: typeof mode) {
    setMode(next);
    submit.reset();
  }

  if (mode === "forgot") return <Forgot onBack={() => change("in")} />;
  const problem = params.get("sso");
  const next = problem ? "/" : pathname + search;
  const canJoin = !!token || settings?.open_sign_up;
  const passwords = settings?.passwords ?? true;
  return (
    <Front title={joining ? "Create your Slipway account" : "Sign in to Slipway"}>
      {invitation.data && (
        <p className="rounded-lg border border-primary/40 bg-primary/5 p-3 text-center text-sm">
          {invitation.data.invited_by} invited you to join <span className="font-medium">{invitation.data.org_name}</span>.
        </p>
      )}
      {invitation.isError && <ErrorText>{invitation.error.message}</ErrorText>}
      {problem && <ErrorText>{SSO_PROBLEMS[problem] ?? SSO_PROBLEMS.failed}</ErrorText>}
      {settings?.sso && (
        // A real link: the browser has to leave this page for the other service.
        <Button asChild size="lg" variant={passwords ? "outline" : "default"}><a href={`/api/auth/sso/start?next=${encodeURIComponent(next)}`}>Continue with {settings.sso}</a></Button>
      )}
      {settings?.sso && passwords && <p className="flex items-center gap-3 text-xs text-muted-foreground before:h-px before:flex-1 before:bg-border after:h-px after:flex-1 after:bg-border">or</p>}
      {passwords && (
        <form onSubmit={onSubmit} className="grid gap-4">
          {joining && <Field label="Name"><Input name="name" autoComplete="name" required maxLength={80} /></Field>}
          <Field label="Email"><Input key={invitation.data?.email} name="email" type="email" autoComplete="email" required defaultValue={invitation.data?.email} /></Field>
          <Field label={joining ? "Password (at least 10 characters)" : "Password"}>
            <Input
              name="password" type="password" required
              minLength={joining ? 10 : undefined}
              autoComplete={joining ? "new-password" : "current-password"}
            />
          </Field>
          {joining && settings?.legal && <AgreeBox />}
          {submit.isError && <ErrorText>{submit.error.message}</ErrorText>}
          <Button type="submit" size="lg" pending={submit.isPending}>{joining ? "Create account" : "Sign in"}</Button>
          {!joining && settings?.mail && <Button variant="link" className="h-auto justify-self-center p-0 text-muted-foreground" onClick={() => change("forgot")}>Forgot your password?</Button>}
        </form>
      )}
      {passwords && (joining || canJoin) && (
        <p className="text-center text-sm text-muted-foreground">
          {joining ? "Already have an account?" : "New here?"}
          <Button variant="link" className="px-1.5" onClick={() => change(joining ? "in" : "up")}>{joining ? "Sign in" : "Create an account"}</Button>
        </p>
      )}
      {settings && !canJoin && <p className="text-center text-sm text-muted-foreground">New people need an invitation from someone who is here already.</p>}
    </Front>
  );
}

function Forgot({ onBack }: { onBack: () => void }) {
  const send = useMutation({ mutationFn: api.forgotPassword });
  useTitle("New password");
  return (
    <Front title="Set a new password">
      {send.isSuccess ? (
        <p role="status" className="animate-in rounded-lg border border-primary/40 bg-primary/5 p-3 text-center text-sm fade-in-0">If there is an account with that address, a link is on its way. It works for one hour.</p>
      ) : (
        <form className="grid gap-4" onSubmit={(e) => { e.preventDefault(); send.mutate(String(new FormData(e.currentTarget).get("email"))); }}>
          <Field label="Email"><Input name="email" type="email" autoComplete="email" required /></Field>
          {send.isError && <ErrorText>{send.error.message}</ErrorText>}
          <Button type="submit" size="lg" pending={send.isPending}>Send me a link</Button>
        </form>
      )}
      <Button variant="link" className="justify-self-center" onClick={onBack}>Back to sign in</Button>
    </Front>
  );
}
