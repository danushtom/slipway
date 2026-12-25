import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { Link, useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "../api";
import { useTitle } from "../hooks";
import { ErrorText, Field } from "../ui";
import { Front } from "./SignIn";

/** Where the link in an email about a new password leads. */
export function ResetPassword({ token }: { token: string }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const reset = useMutation({
    mutationFn: (password: string) => api.resetPassword({ token, password }),
    onSuccess: (user) => {
      client.clear();
      client.setQueryData(["me"], user);
      navigate("/", { replace: true });
      toast.success("Your new password is set. Other devices are signed out.");
    },
  });
  useTitle("New password");
  return (
    <Front title="Choose a new password">
      <form className="grid gap-4" onSubmit={(e) => { e.preventDefault(); reset.mutate(String(new FormData(e.currentTarget).get("password"))); }}>
        <Field label="New password (at least 10 characters)"><Input name="password" type="password" required minLength={10} maxLength={256} autoComplete="new-password" /></Field>
        {reset.isError && <ErrorText>{reset.error.message}</ErrorText>}
        <Button type="submit" size="lg" pending={reset.isPending}>Save and sign in</Button>
      </form>
    </Front>
  );
}

/** Where the link that confirms an address leads. Opening it is all it takes. */
export function ConfirmEmail({ token }: { token: string }) {
  const client = useQueryClient();
  const confirm = useMutation({ mutationFn: api.confirmEmail, onSuccess: () => client.invalidateQueries({ queryKey: ["me"] }) });
  const { mutate } = confirm;
  const sent = useRef(false);
  useEffect(() => {
    // The link works once, and React runs effects twice while developing.
    if (sent.current) return;
    sent.current = true;
    mutate(token);
  }, [mutate, token]);
  useTitle("Confirm email");
  return (
    <Front title={confirm.isSuccess ? "Your email address is confirmed" : confirm.isError ? "That did not work" : "Confirming your address"}>
      {confirm.isError && <ErrorText>{confirm.error.message}</ErrorText>}
      {(confirm.isSuccess || confirm.isError) && <Button asChild size="lg"><Link to="/">Go to Slipway</Link></Button>}
    </Front>
  );
}
