import { useEffect, useRef } from "react";
import { NavLink, useLocation } from "react-router";
import { Glide } from "./Glide";
import { cn } from "./lib/utils";

/** Links between the pages of a section. An empty path is the section's first page. */
export function TabNav({ label, tabs, base = "" }: { label: string; tabs: [path: string, label: string][]; /** Put before each path. */ base?: string }) {
  const nav = useRef<HTMLElement>(null);
  const { pathname } = useLocation();
  // On a narrow screen the tabs scroll sideways; keeps the open one in view.
  useEffect(() => {
    nav.current?.querySelector("[aria-current=page]")?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [pathname]);
  return (
    <nav ref={nav} aria-label={label} className="no-scrollbar relative flex gap-5 max-lg:order-last max-lg:w-full max-lg:overflow-x-auto max-lg:overflow-y-hidden">
      <Glide along="x" className="-bottom-px h-0.5 rounded-full bg-primary max-lg:bottom-0" />
      {tabs.map(([path, name]) => (
        <NavLink
          key={path} to={base + path} end={path === ""}
          className={({ isActive }) => cn(
            "relative flex h-12 items-center text-muted-foreground transition-colors hover:text-foreground shrink-0 max-lg:h-10",
            "after:absolute after:inset-x-0 after:-bottom-px after:h-0.5 max-lg:after:bottom-0 after:origin-center after:scale-x-0 after:rounded-full after:transition-transform after:duration-200",
            isActive ? "font-medium text-foreground" : "hover:after:scale-x-50 hover:after:bg-border",
          )}
        >
          {name}
        </NavLink>
      ))}
    </nav>
  );
}
