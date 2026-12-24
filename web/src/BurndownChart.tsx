import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import type { PointerEvent } from "react";
import { api } from "./api";
import type { ProjectPath, Sprint } from "./api";
import { burndown, ticks } from "./burndown";
import type { BurndownDay, Unit } from "./burndown";
import { Button } from "./components/ui/button";
import { Skeleton } from "./components/ui/skeleton";
import { formatDay, parseDay } from "./dates";
import { useToday } from "./hooks";
import { Loading } from "./loading";
import { cn } from "./lib/utils";
import { ErrorText } from "./ui";

const HEIGHT = 260;
const MARGIN = { top: 16, right: 52, bottom: 28, left: 36 };
/** One step brighter than the accent, which is too grey for a thin line. */
const LINE = "#0d9488";

const round = (value: number) => Number(value.toFixed(1));

export function Burndown({ path, sprint }: { path: ProjectPath; sprint: Sprint }) {
  const today = useToday();
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const [chosen, setUnit] = useState<Unit | null>(null);
  const changes = useQuery({
    queryKey: ["burndown", path, sprint.id, zone],
    queryFn: () => api.burndown(path, sprint.id, zone),
  });
  if (changes.isError && !changes.data) return <ErrorText>{changes.error.message}</ErrorText>;
  if (!changes.data) return <Loading><Skeleton className="h-72" /></Loading>;
  if (changes.data.length === 0) return <p className="text-muted-foreground">Add items to this sprint to see its burndown.</p>;

  // Teams that don't estimate get a useful chart without choosing anything.
  const unit = chosen ?? (changes.data.some((c) => c.points !== 0) ? "points" : "items");
  const days = burndown(sprint, changes.data, today, unit);
  if (days.length > 0 && today < sprint.start) return <p className="text-muted-foreground">The chart starts with the sprint, on {formatDay(sprint.start)}.</p>;

  return (
    <figure className="grid animate-in gap-3 duration-200 fade-in-0">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
        <figcaption className="font-medium">Work left at the end of each day</figcaption>
        <ul className="flex gap-4 text-xs text-muted-foreground">
          <li className="flex items-center gap-1.5"><svg width="16" height="8" aria-hidden="true"><path d="M0 4h16" stroke={LINE} strokeWidth="2" /></svg>Left</li>
          <li className="flex items-center gap-1.5"><svg width="16" height="8" aria-hidden="true"><path d="M0 4h16" stroke="currentColor" strokeWidth="1.5" strokeDasharray="6 4" /></svg>Ideal pace</li>
        </ul>
        <div role="group" aria-label="Count by" className="ml-auto flex rounded-full border p-0.5">
          {(["points", "items"] as const).map((u) => (
            <Button key={u} variant="ghost" size="xs" aria-pressed={u === unit} className={cn("capitalize", u === unit && "bg-muted")} onClick={() => setUnit(u)}>{u}</Button>
          ))}
        </div>
      </div>
      <Chart days={days} unit={unit} />
      <details className="text-muted-foreground">
        <summary className="cursor-pointer">Show as a table</summary>
        <table className="mt-2 w-full max-w-md text-left tabular-nums">
          <thead><tr>{["Day", "Left", "Ideal", "In sprint"].map((h) => <th key={h} className="py-1 font-medium">{h}</th>)}</tr></thead>
          <tbody>
            {days.filter((d) => d.left !== null).map((d) => (
              <tr key={d.day} className="border-t"><td className="py-1">{formatDay(d.day)}</td><td>{round(d.left!)}</td><td>{round(d.ideal)}</td><td>{round(d.scope!)}</td></tr>
            ))}
          </tbody>
        </table>
      </details>
    </figure>
  );
}

function Chart({ days, unit }: { days: BurndownDay[]; unit: Unit }) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [active, setActive] = useState<number | null>(null);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry!.contentRect.width));
    observer.observe(box.current!);
    return () => observer.disconnect();
  }, []);

  const known = days.filter((d) => d.left !== null);
  const scale = ticks(Math.max(...days.map((d) => Math.max(d.left ?? 0, d.ideal))));
  const top = scale.at(-1)!;
  const plotWidth = Math.max(0, width - MARGIN.left - MARGIN.right);
  const bottom = HEIGHT - MARGIN.bottom;
  const x = (i: number) => MARGIN.left + (days.length === 1 ? plotWidth / 2 : (i / (days.length - 1)) * plotWidth);
  const y = (value: number) => bottom - (value / top) * (bottom - MARGIN.top);
  const line = known.map((d, i) => `${i ? "L" : "M"}${x(i)} ${y(d.left!)}`).join("");
  const last = known.length - 1;
  // As many day labels as fit side by side.
  const every = Math.max(1, Math.ceil(days.length / Math.max(1, Math.floor(plotWidth / 56))));
  const shown = active === null ? null : days[active];
  const describe = (d: BurndownDay) =>
    `${formatDay(d.day)}: ${d.left === null ? "still to come" : `${round(d.left)} ${unit} left`}, ideal ${round(d.ideal)}`;

  function onPointerMove(event: PointerEvent<HTMLDivElement>) {
    const at = event.clientX - event.currentTarget.getBoundingClientRect().left - MARGIN.left;
    setActive(Math.min(days.length - 1, Math.max(0, Math.round((at / Math.max(1, plotWidth)) * (days.length - 1)))));
  }

  return (
    <div ref={box} className="relative" style={{ height: HEIGHT }} onPointerMove={onPointerMove} onPointerLeave={() => setActive(null)}>
      {width > 0 && (
        <svg width={width} height={HEIGHT} aria-hidden="true" className="text-xs tabular-nums">
          {scale.map((value) => (
            <g key={value}>
              <path d={`M${MARGIN.left} ${y(value)}H${width - MARGIN.right}`} className="stroke-border" />
              <text x={MARGIN.left - 8} y={y(value)} dy="0.32em" textAnchor="end" className="fill-muted-foreground">{value}</text>
            </g>
          ))}
          {days.map((d, i) => i % every === 0 && (
            <text key={d.day} x={x(i)} y={HEIGHT - 8} textAnchor="middle" className="fill-muted-foreground">{formatDay(d.day)}</text>
          ))}
          <path d={`M${x(0)} ${y(days[0]!.ideal)}L${x(days.length - 1)} ${y(days.at(-1)!.ideal)}`} fill="none" strokeWidth="1.5" strokeDasharray="6 4" className="stroke-muted-foreground" />
          {known.length > 1 && <path d={`${line}L${x(last)} ${bottom}L${x(0)} ${bottom}Z`} fill={LINE} opacity="0.1" />}
          <path d={line} fill="none" stroke={LINE} strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />
          {active !== null && <path d={`M${x(active)} ${MARGIN.top}V${bottom}`} className="stroke-foreground/30" />}
          {active !== null && <circle cx={x(active)} cy={y(days[active]!.ideal)} r="4" strokeWidth="2" className="fill-muted-foreground stroke-background" />}
          {[last, active].map((i) => i !== null && known[i] && (
            <circle key={i === last ? "end" : "active"} cx={x(i)} cy={y(known[i].left!)} r="4.5" fill={LINE} strokeWidth="2" className="stroke-background" />
          ))}
          {last >= 0 && <text x={x(last) + 10} y={y(known[last]!.left!)} dy="0.32em" className="fill-foreground font-medium">{round(known[last]!.left!)} left</text>}
        </svg>
      )}
      {/* An invisible slider gives the keyboard, touch and screen readers the same details. */}
      <input
        type="range" min={0} max={days.length - 1} value={active ?? Math.max(0, last)} aria-label="Day of the sprint"
        aria-valuetext={describe(days[active ?? Math.max(0, last)]!)}
        onChange={(e) => setActive(Number(e.target.value))} onFocus={() => setActive((i) => i ?? Math.max(0, last))} onBlur={() => setActive(null)}
        className="peer absolute inset-0 size-full cursor-crosshair touch-pan-y opacity-0"
      />
      <div className="pointer-events-none absolute inset-0 rounded-md peer-focus-visible:ring-3 peer-focus-visible:ring-ring/50" />
      {shown && (
        <div
          className="pointer-events-none absolute top-0 z-10 grid min-w-32 gap-1 rounded-lg border bg-popover p-2.5 text-xs shadow-md"
          style={x(active!) > width / 2 ? { right: width - x(active!) + 12 } : { left: x(active!) + 12 }}
        >
          <p className="text-muted-foreground">{formatDay(shown.day)}, {parseDay(shown.day).toLocaleDateString(undefined, { weekday: "short" })}</p>
          {shown.left !== null && (
            <p className="flex items-center gap-1.5"><svg width="12" height="8" aria-hidden="true"><path d="M0 4h12" stroke={LINE} strokeWidth="2" /></svg><strong className="font-semibold">{round(shown.left)}</strong><span className="text-muted-foreground">left of {round(shown.scope!)}</span></p>
          )}
          <p className="flex items-center gap-1.5"><svg width="12" height="8" aria-hidden="true" className="text-muted-foreground"><path d="M0 4h12" stroke="currentColor" strokeWidth="1.5" strokeDasharray="4 2" /></svg><strong className="font-semibold">{round(shown.ideal)}</strong><span className="text-muted-foreground">ideal</span></p>
        </div>
      )}
    </div>
  );
}
