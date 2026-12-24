import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router";
import { Button } from "@/components/ui/button";
import { api } from "../api";
import type { User } from "../api";
import { useTitle } from "../hooks";
import { LineSkeletons } from "../loading";
import { ErrorText } from "../ui";
import { TopBar, useSignOut } from "./TopBar";

export function Join({ me }: { me: User }) {
  const token = useParams().token ?? "";
  const client = useQueryClient();
  const navigate = useNavigate();
  const signOut = useSignOut(window.location.pathname);
  const invitation = useQuery({ queryKey: ["invitation", token], queryFn: () => api.invitation(token) });
  const accept = useMutation({
    mutationFn: () => api.acceptInvitation(token),
    onSuccess: async ({ slug }) => {
      await client.invalidateQueries({ queryKey: ["orgs"] });
      navigate(`/o/${slug}`, { replace: true });
    },
  });
  useTitle("Invitation");
  const data = invitation.data;

  return (
    <>
      <TopBar me={me} />
      <main id="main" tabIndex={-1} className="mx-auto grid max-w-md animate-in justify-items-center gap-4 px-4 py-16 text-center text-sm duration-200 outline-none fade-in-0 slide-in-from-bottom-1">
        {invitation.isPending && <div className="w-full"><LineSkeletons /></div>}
        {invitation.isError && (
          <>
            <h1 className="text-xl font-semibold">This invitation can't be used</h1>
            <p>{invitation.error.message}</p>
            <Button asChild variant="outline"><Link to="/">Go to your projects</Link></Button>
          </>
        )}
        {data && (
          <>
            <h1 className="text-xl font-semibold">Join {data.org_name}</h1>
            <p className="text-muted-foreground">{data.invited_by} invited {data.email}.</p>
            {data.email === me.email ? (
              <Button size="lg" pending={accept.isPending} onClick={() => accept.mutate()}>Join organisation</Button>
            ) : (
              <>
                <p>You are signed in as {me.email}. Sign in with the invited address to join.</p>
                <Button variant="outline" pending={signOut.isPending} onClick={() => signOut.mutate()}>Sign out</Button>
              </>
            )}
            {accept.isError && <ErrorText>{accept.error.message}</ErrorText>}
          </>
        )}
      </main>
    </>
  );
}
