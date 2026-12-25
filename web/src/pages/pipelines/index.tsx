import { Outlet } from "react-router";
import { useProject } from "../../data";
import { TabNav } from "../../TabNav";

export { Environments } from "./Environments";
export { RunPage } from "./RunPage";
export { Runs } from "./Runs";
export { Secrets } from "./Secrets";

export function PipelinesShell() {
  const { path, project } = useProject();
  const tabs: [string, string][] = [["", "Runs"], ["environments", "Environments"]];
  if (project.role === "admin") tabs.push(["secrets", "Secrets"]);
  return (
    <div className="text-sm">
      <div className="mb-4 border-b"><TabNav label="Pipelines" tabs={tabs} base={`/o/${path.replace("/", "/p/")}/pipelines/`} /></div>
      <Outlet />
    </div>
  );
}
