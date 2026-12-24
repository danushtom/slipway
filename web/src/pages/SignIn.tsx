import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import type { FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import { useTitle } from "../hooks";
import { ErrorText, Field } from "../ui";

/** With an invitation it says who it is from, and starts at creating an account. */
export function SignIn({ invitation: token }: { invitation?: string }) {
  const invitation = useQuery({ queryKey: ["invitation", token], queryFn: () => api.invitation(token!), enabled: !!token });
  const client = useQueryClient();
  const [joining, setJoining] = useState(!!token);
  useTitle(joining ? "Create account" : "Sign in");
  const submit = useMutation({
    mutationFn: (body: { name: string; email: string; password: string }) =>
      joining ? api.signUp(body) : api.signIn({ email: body.email, password: body.password }),
    onSuccess: (user) => client.setQueryData(["me"], user),
  });

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const read = (name: string) => String(form.get(name) ?? "");
    submit.mutate({ name: read("name"), email: read("email"), password: read("password") });
  }

  return (
    <main className="grid min-h-dvh place-items-center p-4">
      <div className="grid w-full max-w-sm animate-in gap-6 duration-300 fade-in-0 slide-in-from-bottom-2">
        <div className="grid justify-items-center gap-3 text-center">
          <img src="/mark.svg" alt="" className="size-9" />
          <h1 className="text-xl font-semibold">{joining ? "Create your Slipway account" : "Sign in to Slipway"}</h1>
        </div>
        {invitation.data && (
          <p className="rounded-lg border border-primary/40 bg-primary/5 p-3 text-center text-sm">
            {invitation.data.invited_by} invited you to join <span className="font-medium">{invitation.data.org_name}</span>.
          </p>
        )}
        {invitation.isError && <ErrorText>{invitation.error.message}</ErrorText>}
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
          {submit.isError && <ErrorText>{submit.error.message}</ErrorText>}
          <Button type="submit" size="lg" pending={submit.isPending}>{joining ? "Create account" : "Sign in"}</Button>
        </form>
        <p className="text-center text-sm text-muted-foreground">
          {joining ? "Already have an account?" : "New here?"}
          <Button variant="link" className="px-1.5" onClick={() => { setJoining(!joining); submit.reset(); }}>
            {joining ? "Sign in" : "Create an account"}
          </Button>
        </p>
      </div>
    </main>
  );
}
