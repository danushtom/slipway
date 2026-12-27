import {
  BookOpenIcon, BoxIcon, ChartColumnIcon, ClipboardCheckIcon, CodeXmlIcon, FilterIcon, ListTreeIcon, PanelLeftIcon, SettingsIcon, SquareKanbanIcon, TimerIcon, UsersIcon, WorkflowIcon,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useState } from "react";
import { NavLink } from "react-router";
import { Button } from "./components/ui/button";
import { Glide } from "./Glide";
import { cn } from "./lib/utils";

/** The parts of a project, in groups. */
export const SECTIONS: { path: string; label: string; icon: LucideIcon }[][] = [
  [
    { path: "board", label: "Board", icon: SquareKanbanIcon },
    { path: "backlog", label: "Backlog", icon: ListTreeIcon },
    { path: "sprints", label: "Sprints", icon: TimerIcon },
    { path: "queries", label: "Queries", icon: FilterIcon },
    { path: "dashboard", label: "Dashboard", icon: ChartColumnIcon },
  ],
  [
    { path: "code", label: "Code", icon: CodeXmlIcon },
    { path: "pipelines", label: "Pipelines", icon: WorkflowIcon },
    { path: "packages", label: "Packages", icon: BoxIcon },
  ],
  [
    { path: "docs", label: "Docs", icon: BookOpenIcon },
    { path: "tests", label: "Tests", icon: ClipboardCheckIcon },
  ],
  [{ path: "people", label: "People", icon: UsersIcon }],
];

const SETTINGS = { path: "settings", label: "Settings", icon: SettingsIcon };
const NAME = "slipway:menu";

export const sectionsFor = (isAdmin: boolean) => (isAdmin ? [...SECTIONS.slice(0, -1), [...SECTIONS.at(-1)!, SETTINGS]] : SECTIONS);

/** The menu beside a project's pages. It folds to icons, to leave the pages more room. */
export function SideNav({ isAdmin }: { isAdmin: boolean }) {
  const [narrow, setNarrow] = useState(() => {
    try {
      return localStorage.getItem(NAME) === "narrow";
    } catch {
      return false;
    }
  });
  function fold() {
    setNarrow(!narrow);
    try {
      localStorage.setItem(NAME, narrow ? "wide" : "narrow");
    } catch {
      // Only means that it starts out wide next time.
    }
  }
  return (
    <nav aria-label="Project" className={cn("no-scrollbar relative flex shrink-0 flex-col overflow-x-hidden overflow-y-auto border-r p-2 text-sm transition-[width] duration-200 ease-out max-lg:hidden", narrow ? "w-13" : "w-44")}>
      <Glide along="y" className="inset-x-2 rounded-lg bg-primary/10" />
      {sectionsFor(isAdmin).map((group, i) => (
        <div key={i} className={cn("space-y-0.5", i > 0 && "mt-2 border-t pt-2")}>
          {group.map(({ path, label, icon: Icon }) => (
            <NavLink
              key={path} to={path} title={narrow ? label : undefined}
              className={({ isActive }) => cn(
                "relative flex h-8 items-center gap-2.5 rounded-lg px-2.5 text-muted-foreground transition-colors duration-150 outline-none hover:bg-muted hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50",
                isActive && "font-medium text-primary hover:bg-primary/5 hover:text-primary",
              )}
            >
              <Icon className="size-4 shrink-0" aria-hidden="true" /><span className={cn("truncate transition-opacity duration-150", narrow && "opacity-0")}>{label}</span>
            </NavLink>
          ))}
        </div>
      ))}
      <Button variant="ghost" size="icon" className="mt-auto rounded-lg text-muted-foreground" aria-label={narrow ? "Unfold the menu" : "Fold the menu"} aria-expanded={!narrow} onClick={fold}><PanelLeftIcon /></Button>
    </nav>
  );
}
