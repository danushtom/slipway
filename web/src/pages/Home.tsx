import { useQuery } from "@tanstack/react-query";
import { Navigate } from "react-router";
import { api } from "../api";
import type { User } from "../api";
import { ListSkeletons } from "../loading";
import { ErrorText } from "../ui";
import { NewOrg } from "./NewOrg";
import { lastOrg } from "./OrgShell";
import { TopBar } from "./TopBar";

/** Goes to the organisation used last. Someone who has none yet starts by making one. */
export function Home({ me }: { me: User }) {
  const orgs = useQuery({ queryKey: ["orgs"], queryFn: api.orgs });
  if (!orgs.data) {
    return (
      <>
        <TopBar me={me} />
        <main id="main" className="p-4">
          {orgs.isError ? <ErrorText>{orgs.error.message}</ErrorText> : <ListSkeletons />}
        </main>
      </>
    );
  }
  const org = orgs.data.find((o) => o.slug === lastOrg()) ?? orgs.data[0];
  return org ? <Navigate to={`/o/${org.slug}`} replace /> : <NewOrg me={me} first />;
}
