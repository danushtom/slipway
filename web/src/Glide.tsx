import { useLayoutEffect, useRef, useState } from "react";
import { useLocation } from "react-router";
import { cn } from "./lib/utils";

/** The mark of the open entry in a menu. It glides from one entry to the next instead of jumping. */
export function Glide({ along, className }: { /** Down a menu, or across tabs. */ along: "x" | "y"; className: string }) {
  useLocation();
  const mark = useRef<HTMLSpanElement>(null);
  const [place, setPlace] = useState<{ at: number; size: number } | null>(null);
  // After every change of the menu, and when its entries change their size.
  useLayoutEffect(() => {
    const menu = mark.current!.parentElement!;
    const measure = () => {
      const link = menu.querySelector<HTMLElement>("a[aria-current=page]");
      const at = link && (along === "x" ? link.offsetLeft : link.offsetTop);
      const size = link && (along === "x" ? link.offsetWidth : link.offsetHeight);
      setPlace((old) => (at === null || !size ? null : old?.at === at && old.size === size ? old : { at, size: size! }));
    };
    measure();
    const watch = new ResizeObserver(measure);
    for (const link of menu.querySelectorAll("a")) watch.observe(link);
    return () => watch.disconnect();
  });
  return (
    <span
      ref={mark} aria-hidden="true"
      // Shown for the first time, it is simply there: only a mark that has a place can glide.
      className={cn("pointer-events-none absolute", place ? "duration-300 ease-[cubic-bezier(0.32,0.72,0,1)]" : "invisible", along === "x" ? "left-0 transition-[translate,width]" : "top-0 transition-[translate,height]", className)}
      style={place ? (along === "x" ? { translate: `${place.at}px 0`, width: place.size } : { translate: `0 ${place.at}px`, height: place.size }) : { transition: "none" }}
    />
  );
}
