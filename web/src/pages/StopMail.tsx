import { useMutation } from "@tanstack/react-query";
import { Link } from "react-router";
import { Button } from "@/components/ui/button";
import { useTitle } from "../hooks";
import { ownApi } from "../ownApi";
import { ErrorText } from "../ui";
import { Front } from "./SignIn";

/** Where the last link in an email leads. It takes a click, as some mail programs open every
 *  link in an email to check it. */
export function StopMail({ token }: { token: string }) {
  const stop = useMutation({ mutationFn: () => ownApi.stopMail(token) });
  useTitle("No more emails");
  return (
    <Front title={stop.isSuccess ? "No more emails" : "Stop these emails?"}>
      <div className="grid gap-4 text-center text-sm">
        <p className="text-muted-foreground">
          {stop.isSuccess
            ? "You get no more news or invitations by email. With an account, you can turn them on again in your profile."
            : "You then get no more news about your work, and no invitations. Emails that you ask for yourself, such as for a new password, still arrive."}
        </p>
        {stop.isError && <ErrorText>{stop.error.message}</ErrorText>}
        {stop.isSuccess
          ? <Button asChild variant="outline" size="lg"><Link to="/">Go to Slipway</Link></Button>
          : <Button size="lg" pending={stop.isPending} onClick={() => stop.mutate()}>Stop them</Button>}
      </div>
    </Front>
  );
}
