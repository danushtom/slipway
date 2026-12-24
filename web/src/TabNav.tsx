import { NavLink } from "react-router";
import { cn } from "./lib/utils";

/** Links between the pages of a section. An empty path is the section's first page. */
export function TabNav({ label, tabs }: { label: string; tabs: [path: string, label: string][] }) {
  return (
    <nav aria-label={label} className="flex gap-5 max-sm:order-last max-sm:w-full max-sm:overflow-x-auto max-sm:overflow-y-hidden">
      {tabs.map(([path, name]) => (
        <NavLink
          key={path} to={path} end={path === ""}
          className={({ isActive }) => cn(
            "relative flex h-12 items-center text-muted-foreground transition-colors hover:text-foreground max-sm:h-10",
            "after:absolute after:inset-x-0 after:-bottom-px after:h-0.5 max-sm:after:bottom-0 after:origin-center after:scale-x-0 after:rounded-full after:bg-primary after:transition-transform after:duration-200",
            isActive ? "font-medium text-foreground after:scale-x-100" : "hover:after:scale-x-50 hover:after:bg-border",
          )}
        >
          {name}
        </NavLink>
      ))}
    </nav>
  );
}
