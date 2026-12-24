import { useIsMutating, useQuery } from "@tanstack/react-query";
import { Link, Navigate, Route, Routes, useMatch } from "react-router";
import { ApiError, api } from "./api";
import { Button } from "./components/ui/button";
import { useLeaveWarning } from "./hooks";
import { useLive } from "./live";
import { Loading } from "./loading";
import { Backlog } from "./pages/Backlog";
import { Board } from "./pages/Board";
import { DashboardPage } from "./pages/DashboardPage";
import { Home } from "./pages/Home";
import { Join } from "./pages/Join";
import { Members } from "./pages/Members";
import { NewOrg } from "./pages/NewOrg";
import { OrgSettings } from "./pages/OrgSettings";
import { OrgShell } from "./pages/OrgShell";
import { People } from "./pages/People";
import { PlanPage } from "./pages/PlanPage";
import { ProjectSettings } from "./pages/ProjectSettings";
import { ProjectShell } from "./pages/ProjectShell";
import { Projects } from "./pages/Projects";
import { Queries } from "./pages/Queries";
import { SignIn } from "./pages/SignIn";
import { Sprints } from "./pages/Sprints";

export function App() {
  useLeaveWarning(useIsMutating() > 0);
  const invitation = useMatch("/join/:token")?.params.token;
  const me = useQuery({
    queryKey: ["me"],
    queryFn: () =>
      api.me().catch((error) => {
        if (error instanceof ApiError && error.status === 401) return null;
        throw error;
      }),
    staleTime: Infinity,
  });

  useLive(!!me.data);

  if (me.isPending) {
    return (
      <Loading className="grid min-h-dvh place-items-center">
        <img src="/mark.svg" alt="" className="size-9 animate-pulse motion-reduce:animate-none" />
      </Loading>
    );
  }
  if (me.isError) {
    return (
      <div className="grid justify-items-center gap-3 p-12 text-center text-sm">
        <p>{me.error.message}</p>
        <Button variant="outline" onClick={() => me.refetch()}>Try again</Button>
      </div>
    );
  }
  if (!me.data) return <SignIn key={invitation} invitation={invitation} />;

  return (
    <Routes>
      <Route index element={<Home me={me.data} />} />
      <Route path="new" element={<NewOrg me={me.data} />} />
      <Route path="join/:token" element={<Join me={me.data} />} />
      <Route path="o/:org" element={<OrgShell me={me.data} />}>
        <Route index element={<Projects />} />
        <Route path="members" element={<Members />} />
        <Route path="plan" element={<PlanPage />} />
        <Route path="settings" element={<OrgSettings />} />
      </Route>
      <Route path="o/:org/p/:key" element={<ProjectShell me={me.data} />}>
        <Route index element={<Navigate to="board" replace />} />
        <Route path="board" element={<Board />} />
        <Route path="backlog" element={<Backlog />} />
        <Route path="sprints" element={<Sprints />} />
        <Route path="queries" element={<Queries />} />
        <Route path="dashboard" element={<DashboardPage />} />
        <Route path="people" element={<People me={me.data} />} />
        <Route path="settings" element={<ProjectSettings />} />
      </Route>
      <Route path="*" element={<p className="p-12 text-center text-sm">There is no page here. <Link to="/" className="text-primary underline">Go to your projects</Link></p>} />
    </Routes>
  );
}
