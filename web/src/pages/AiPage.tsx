import { Link } from "react-router";
import { AiSettings } from "../ai/Settings";
import { useTitle } from "../hooks";
import { PageHead } from "../ui";
import { useOrg } from "./OrgShell";

export function AiPage() {
  const { org, isAdmin } = useOrg();
  useTitle("AI", org.name);
  if (!isAdmin) return <p>Only owners and admins can change these settings.</p>;
  return (
    <>
      <PageHead title="AI"><Link to="/ai" className="text-primary underline underline-offset-4">Connect an AI app of your own</Link></PageHead>
      <AiSettings org={org.slug} />
    </>
  );
}
