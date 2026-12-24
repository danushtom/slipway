import { useEffect, useRef, useState } from "react";
import type { Unit } from "./burndown";
import { Button } from "./components/ui/button";
import { cn } from "./lib/utils";

/** One step brighter than the accent, which is too grey for thin marks. */
export const TEAL = "#0d9488";
/** For what a chart compares against. */
export const CONTEXT = "#c4c4c4";

export const round = (value: number) => Number(value.toFixed(1));
export const timeZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone;

/** Width of an element as it changes, for charts that fill the space they get. */
export function useWidth() {
  const ref = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry!.contentRect.width));
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, []);
  return { ref, width };
}

export function UnitToggle({ unit, onChange }: { unit: Unit; onChange: (unit: Unit) => void }) {
  return (
    <div role="group" aria-label="Count by" className="ml-auto flex rounded-full border p-0.5">
      {(["points", "items"] as const).map((u) => (
        <Button key={u} variant="ghost" size="xs" aria-pressed={u === unit} className={cn("capitalize", u === unit && "bg-muted")} onClick={() => onChange(u)}>{u}</Button>
      ))}
    </div>
  );
}
