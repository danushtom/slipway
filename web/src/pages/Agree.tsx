import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import type { Me } from "../api";
import { useTitle } from "../hooks";
import { OwnData } from "../OwnData";
import { ownApi } from "../ownApi";
import { ErrorText } from "../ui";
import { Front } from "./SignIn";
import { useSignOut } from "./TopBar";

/** The line people tick. The links open beside the page, so nothing typed gets lost. */
export function AgreeBox({ checked, onChange }: { checked?: boolean; onChange?: (yes: boolean) => void }) {
  const link = "text-primary underline underline-offset-2";
  return (
    <label className="flex items-start gap-2 text-sm">
      <input type="checkbox" required className="mt-0.5 size-4 shrink-0 accent-primary" checked={checked} onChange={(e) => onChange?.(e.target.checked)} />
      <span>I am at least 18 years old, agree to the <a className={link} href="/legal/terms" target="_blank" rel="noreferrer">terms</a>, and have read the <a className={link} href="/legal/privacy" target="_blank" rel="noreferrer">privacy policy</a>.</span>
    </label>
  );
}

/** Asks those who have not agreed to what is valid now: people from before there were terms,
 *  people who came through another service, and everyone when the terms change. */
export function Agree({ me, date }: { me: Me; date: string }) {
  const client = useQueryClient();
  const signOut = useSignOut();
  const [yes, setYes] = useState(false);
  const [no, setNo] = useState(false);
  const agree = useMutation({
    mutationFn: () => ownApi.agree(date),
    onSuccess: () => client.setQueryData<Me>(["me"], (old) => old && { ...old, agreed: date }),
  });
  useTitle("Terms");
  return (
    <Front title={me.agreed ? "Our terms have changed" : "Before you go on"}>
      <form className="grid gap-4 text-sm" onSubmit={(e) => { e.preventDefault(); agree.mutate(); }}>
        <p className="text-center text-muted-foreground">You are signed in as {me.email}.</p>
        <AgreeBox checked={yes} onChange={setYes} />
        {agree.isError && <ErrorText>{agree.error.message}</ErrorText>}
        <Button type="submit" size="lg" disabled={!yes} pending={agree.isPending}>Continue</Button>
        <div className="flex justify-center gap-4">
          <Button variant="link" className="h-auto p-0 text-muted-foreground" aria-expanded={no} onClick={() => setNo(!no)}>I don't agree</Button>
          <Button variant="link" className="h-auto p-0 text-muted-foreground" pending={signOut.isPending} onClick={() => signOut.mutate()}>Sign out</Button>
        </div>
      </form>
      {no && (
        <div className="grid animate-in justify-items-center gap-3 rounded-lg border p-4 text-center text-sm duration-200 fade-in-0 slide-in-from-top-1">
          <p>Then you can't go on using Slipway here. Your data is still yours.</p>
          <OwnData me={me} />
        </div>
      )}
    </Front>
  );
}
