import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { api } from "./api";
import type { ProjectPath, SprintResult } from "./api";
import { ticks } from "./burndown";
import type { Unit } from "./burndown";
import { averageVelocity } from "./capacity";
import { CONTEXT, TEAL, UnitToggle, round, timeZone, useWidth } from "./charts";
import { Skeleton } from "./components/ui/skeleton";
import { useToday } from "./hooks";
import { Loading } from "./loading";
import { ErrorText } from "./ui";

const HEIGHT = 220;
const MARGIN = { top: 18, right: 92, bottom: 28, left: 36 };
const MAX_BAR = 24;

export function Velocity({ path }: { path: ProjectPath }) {
  const today = useToday();
  const zone = timeZone();
  const [chosen, setUnit] = useState<Unit | null>(null);
  const sprints = useQuery({ queryKey: ["velocity", path, today, zone], queryFn: () => api.velocity(path, today, zone) });
  if (sprints.isError && !sprints.data) return <ErrorText>{sprints.error.message}</ErrorText>;
  if (!sprints.data) return <Loading><Skeleton className="h-64" /></Loading>;
  if (sprints.data.length === 0) return <p className="text-muted-foreground">Velocity shows up once the first sprint has started.</p>;
  const unit = chosen ?? (sprints.data.some((s) => s.planned_points || s.done_points) ? "points" : "items");
  const average = averageVelocity(sprints.data, today, unit);

  return (
    <figure className="grid animate-in gap-3 duration-200 fade-in-0">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
        <figcaption className="font-medium">{average === null ? "Planned and finished work per sprint" : `The team finishes about ${round(average)} ${unit} per sprint`}</figcaption>
        <ul className="flex gap-4 text-xs text-muted-foreground">
          {[["Planned", CONTEXT], ["Finished", TEAL]].map(([label, color]) => (
            <li key={label} className="flex items-center gap-1.5"><span aria-hidden="true" className="size-2.5 rounded-[3px]" style={{ background: color }} />{label}</li>
          ))}
        </ul>
        <UnitToggle unit={unit} onChange={setUnit} />
      </div>
      <Columns sprints={sprints.data} unit={unit} average={average} />
      <details className="text-muted-foreground">
        <summary className="cursor-pointer">Show as a table</summary>
        <table className="mt-2 w-full max-w-md text-left tabular-nums">
          <thead><tr>{["Sprint", "Planned", "Finished"].map((h) => <th key={h} className="py-1 font-medium">{h}</th>)}</tr></thead>
          <tbody>
            {sprints.data.map((s) => <tr key={s.sprint_id} className="border-t"><td className="py-1">{s.name}</td><td>{round(s[`planned_${unit}`])}</td><td>{round(s[`done_${unit}`])}</td></tr>)}
          </tbody>
        </table>
      </details>
    </figure>
  );
}

function Columns({ sprints, unit, average }: { sprints: SprintResult[]; unit: Unit; average: number | null }) {
  const { ref, width } = useWidth();
  const [active, setActive] = useState<number | null>(null);
  const planned = (s: SprintResult) => s[`planned_${unit}`];
  const done = (s: SprintResult) => s[`done_${unit}`];
  const scale = ticks(Math.max(...sprints.map((s) => Math.max(planned(s), done(s))), average ?? 0));
  const bottom = HEIGHT - MARGIN.bottom;
  const plot = Math.max(0, width - MARGIN.left - MARGIN.right);
  const band = plot / sprints.length;
  const bar = Math.min(MAX_BAR, Math.max(4, (band - 10) / 2));
  const y = (value: number) => bottom - (value / scale.at(-1)!) * (bottom - MARGIN.top);
  const middle = (i: number) => MARGIN.left + band * (i + 0.5);
  /** Rounded where the value is, square on the baseline. */
  const column = (x: number, value: number) => {
    const height = bottom - y(value);
    const r = Math.min(4, height);
    return `M${x} ${bottom}v${-(height - r)}q0 ${-r} ${r} ${-r}h${bar - 2 * r}q${r} 0 ${r} ${r}v${height - r}z`;
  };
  const shown = active === null ? null : sprints[active];

  return (
    <div ref={ref} className="relative" style={{ height: HEIGHT }}>
      {width > 0 && (
        <svg width={width} height={HEIGHT} aria-hidden="true" className="text-xs tabular-nums">
          {scale.map((value) => (
            <g key={value}>
              <path d={`M${MARGIN.left} ${y(value)}H${width - MARGIN.right}`} className="stroke-border" />
              <text x={MARGIN.left - 8} y={y(value)} dy="0.32em" textAnchor="end" className="fill-muted-foreground">{value}</text>
            </g>
          ))}
          {sprints.map((s, i) => (
            <g key={s.sprint_id} opacity={active === null || active === i ? 1 : 0.55} className="transition-opacity duration-150">
              {planned(s) > 0 && <path d={column(middle(i) - bar - 1, planned(s))} fill={CONTEXT} />}
              {done(s) > 0 && <path d={column(middle(i) + 1, done(s))} fill={TEAL} />}
              <text x={middle(i) + 1 + bar / 2} y={y(done(s)) - 6} textAnchor="middle" className="fill-foreground font-medium">{round(done(s))}</text>
              <text x={middle(i)} y={HEIGHT - 8} textAnchor="middle" className="fill-muted-foreground">{s.name.length * 7 > band ? `${s.name.slice(0, Math.max(1, Math.floor(band / 7) - 1))}…` : s.name}</text>
            </g>
          ))}
          {average !== null && (
            <>
              <path d={`M${MARGIN.left} ${y(average)}H${width - MARGIN.right}`} strokeWidth="1.5" strokeDasharray="6 4" className="stroke-muted-foreground" />
              <text x={width - MARGIN.right + 6} y={y(average)} dy="0.32em" className="fill-muted-foreground">Average {round(average)}</text>
            </>
          )}
        </svg>
      )}
      <div className="absolute flex" style={{ left: MARGIN.left, right: MARGIN.right, top: 0, bottom: 0 }}>
        {sprints.map((s, i) => (
          <button
            key={s.sprint_id} type="button" className="h-full flex-1 cursor-default rounded-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            aria-label={`${s.name}: ${round(done(s))} of ${round(planned(s))} planned ${unit} finished`}
            onPointerEnter={() => setActive(i)} onPointerLeave={() => setActive(null)} onFocus={() => setActive(i)} onBlur={() => setActive(null)}
          />
        ))}
      </div>
      {shown && (
        <div
          className="pointer-events-none absolute top-0 z-10 grid min-w-32 gap-1 rounded-lg border bg-popover p-2.5 text-xs shadow-md"
          style={middle(active!) > width / 2 ? { right: width - middle(active!) + bar + 8 } : { left: middle(active!) + bar + 8 }}
        >
          <p className="text-muted-foreground">{shown.name}</p>
          <p className="flex items-center gap-1.5"><span className="h-0.5 w-3" style={{ background: TEAL }} /><strong className="font-semibold">{round(done(shown))}</strong><span className="text-muted-foreground">finished</span></p>
          <p className="flex items-center gap-1.5"><span className="h-0.5 w-3" style={{ background: CONTEXT }} /><strong className="font-semibold">{round(planned(shown))}</strong><span className="text-muted-foreground">planned</span></p>
        </div>
      )}
    </div>
  );
}
