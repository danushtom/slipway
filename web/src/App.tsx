import { useIsMutating, useQuery } from "@tanstack/react-query";
import { Suspense, lazy } from "react";
import type { ComponentType } from "react";
import { Link, Navigate, Route, Routes, useMatch } from "react-router";
import { ApiError, api } from "./api";
import { Button } from "./components/ui/button";
import { Agree } from "./pages/Agree";
import { useLeaveWarning } from "./hooks";
import { useLive } from "./live";
import { ListSkeletons, Loading } from "./loading";
import { Backlog } from "./pages/Backlog";
import { Board } from "./pages/Board";
import { Home } from "./pages/Home";
import { Join } from "./pages/Join";
import { ConfirmEmail, ResetPassword } from "./pages/MailLinks";
import { Members } from "./pages/Members";
import { NewOrg } from "./pages/NewOrg";
import { OrgShell } from "./pages/OrgShell";
import { People } from "./pages/People";
import { ProjectShell } from "./pages/ProjectShell";
import { Overview } from "./pages/Overview";
import { Projects } from "./pages/Projects";
import { SignIn, useServerSettings } from "./pages/SignIn";
import { StopMail } from "./pages/StopMail";
import { Sprints } from "./pages/Sprints";

/** Pages that are fetched only when someone first opens one of them. */
function later<T extends Record<string, ComponentType>>(load: () => Promise<T>, name: keyof T) {
  const Page = lazy(async () => ({ default: (await load())[name]! as ComponentType }));
  return <Suspense fallback={<ListSkeletons />}><Page /></Suspense>;
}
const codePage = (name: keyof typeof import("./pages/code")) => later(() => import("./pages/code"), name);
const CODE = {
  shell: codePage("CodeShell"), files: codePage("Files"), commits: codePage("Commits"), commit: codePage("CommitPage"), branches: codePage("Branches"),
  pulls: codePage("Pulls"), newPull: codePage("NewPull"), pull: codePage("PullPage"), settings: codePage("RepoSettings"),
};
const pipelinePage = (name: keyof typeof import("./pages/pipelines")) => later(() => import("./pages/pipelines"), name);
const PIPELINES = {
  shell: pipelinePage("PipelinesShell"), runs: pipelinePage("Runs"), run: pipelinePage("RunPage"), environments: pipelinePage("Environments"), secrets: pipelinePage("Secrets"),
};
const more = {
  audit: later(() => import("./pages/AuditLog"), "AuditLog"),
  dashboard: later(() => import("./pages/DashboardPage"), "DashboardPage"),
  orgSettings: later(() => import("./pages/OrgSettings"), "OrgSettings"),
  ai: later(() => import("./pages/AiPage"), "AiPage"),
  plan: later(() => import("./pages/PlanPage"), "PlanPage"),
  queries: later(() => import("./pages/Queries"), "Queries"),
  settings: later(() => import("./pages/ProjectSettings"), "ProjectSettings"),
};
const docsPage = later(() => import("./pages/docs"), "Docs");
const packagesPage = later(() => import("./pages/Packages"), "Packages");
const testsPage = (name: keyof typeof import("./pages/tests")) => later(() => import("./pages/tests"), name);
const TESTS = { shell: testsPage("TestsShell"), cases: testsPage("Cases"), runs: testsPage("TestRuns"), run: testsPage("TestRunPage") };

const Connect = lazy(() => import("./pages/Connect").then((all) => ({ default: all.Connect })));
const Legal = lazy(() => import("./pages/Legal").then((all) => ({ default: all.Legal })));
const AiApps = lazy(() => import("./pages/AiApps").then((all) => ({ default: all.AiApps })));

export function App() {
  useLeaveWarning(useIsMutating() > 0);
  const invitation = useMatch("/join/:token")?.params.token;
  const reset = useMatch("/reset/:token")?.params.token;
  const confirm = useMatch("/confirm/:token")?.params.token;
  const stop = useMatch("/stop-mail/:token")?.params.token;
  const legal = useMatch("/legal/:page?");
  const settings = useServerSettings();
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

  // These are for everyone, signed in or not.
  if (legal) return <Suspense><Routes><Route path="legal/:page?" element={<Legal />} /></Routes></Suspense>;
  if (stop) return <StopMail token={stop} />;
  if (me.isPending || (me.data && settings.isPending)) {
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
  // Links from emails work whoever is signed in, or nobody.
  if (reset) return <ResetPassword token={reset} />;
  if (confirm) return <ConfirmEmail token={confirm} />;
  if (!me.data) return <SignIn key={invitation} invitation={invitation} />;
  const terms = settings.data?.legal?.date;
  if (terms && me.data.agreed !== terms) return <Agree me={me.data} date={terms} />;

  return (
    <Routes>
      <Route index element={<Home me={me.data} />} />
      <Route path="new" element={<NewOrg me={me.data} />} />
      <Route path="join/:token" element={<Join me={me.data} />} />
      <Route path="connect" element={<Suspense><Connect me={me.data} /></Suspense>} />
      <Route path="ai" element={<Suspense><AiApps me={me.data} /></Suspense>} />
      <Route path="o/:org" element={<OrgShell me={me.data} />}>
        <Route index element={<Overview />} />
        <Route path="projects" element={<Projects />} />
        <Route path="members" element={<Members />} />
        <Route path="plan" element={more.plan} />
        <Route path="ai" element={more.ai} />
        <Route path="audit" element={more.audit} />
        <Route path="settings" element={more.orgSettings} />
      </Route>
      <Route path="o/:org/p/:key" element={<ProjectShell me={me.data} />}>
        <Route index element={<Navigate to="board" replace />} />
        <Route path="board" element={<Board />} />
        <Route path="backlog" element={<Backlog />} />
        <Route path="sprints" element={<Sprints />} />
        <Route path="queries" element={more.queries} />
        <Route path="code" element={CODE.shell} />
        <Route path="code/:repo" element={CODE.shell}>
          <Route index element={<Navigate to="files" replace />} />
          <Route path="files" element={CODE.files} />
          <Route path="commits" element={CODE.commits} />
          <Route path="commits/:sha" element={CODE.commit} />
          <Route path="branches" element={CODE.branches} />
          <Route path="pulls" element={CODE.pulls} />
          <Route path="pulls/new" element={CODE.newPull} />
          <Route path="pulls/:number" element={CODE.pull} />
          <Route path="settings" element={CODE.settings} />
        </Route>
        <Route path="pipelines" element={PIPELINES.shell}>
          <Route index element={PIPELINES.runs} />
          <Route path="environments" element={PIPELINES.environments} />
          <Route path="secrets" element={PIPELINES.secrets} />
          <Route path=":number" element={PIPELINES.run} />
        </Route>
        <Route path="docs" element={docsPage} />
        <Route path="docs/:page" element={docsPage} />
        <Route path="tests" element={TESTS.shell}>
          <Route index element={TESTS.cases} />
          <Route path="runs" element={TESTS.runs} />
          <Route path="runs/:number" element={TESTS.run} />
        </Route>
        <Route path="packages" element={packagesPage} />
        <Route path="dashboard" element={more.dashboard} />
        <Route path="people" element={<People me={me.data} />} />
        <Route path="settings" element={more.settings} />
      </Route>
      <Route path="*" element={<p className="p-12 text-center text-sm">There is no page here. <Link to="/" className="text-primary underline">Go to your projects</Link></p>} />
    </Routes>
  );
}
