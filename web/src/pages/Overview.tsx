import { useQuery } from "@tanstack/react-query";
import { CircleCheckBigIcon, CircleDotIcon, GitPullRequestIcon, HourglassIcon, UserRoundCheckIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import { cn } from "@/lib/utils";
import { Watch } from "../ai/Watch";
import { api } from "../api";
import type { Overview as Data, OverviewItem } from "../api";
import { timeZone } from "../charts";
import { formatAgo, formatDay, parseDay, toDay, addDays } from "../dates";
import { Chart, Columns, NoData, Rows, Split, Stat } from "../graphs";
import { useTitle, useToday } from "../hooks";
import { ListSkeletons } from "../loading";
import { queriesWith } from "../queries";
import { ErrorText, KindIcon, PriorityIcon } from "../ui";
import { useOrg } from "./OrgShell";
import { Projects } from "./Projects";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const span = (from: string) => `${formatDay(from)} to ${formatDay(toDay(addDays(parseDay(from), 6)))}`;

/** All projects that someone can open, at a glance. Everything in it leads to what is behind it. */
export function Overview() {
  const { org } = useOrg();
  const today = useToday();
  const zone = timeZone();
  const query = useQuery({ queryKey: ["overview", org.slug, today, zone], queryFn: () => api.overview(org.slug, today, zone) });
  useTitle("Overview", org.name);
  if (query.isError && !query.data) return <ErrorText>{query.error.message}</ErrorText>;
  if (!query.data) return <ListSkeletons />;
  // Someone who has no project yet begins with the list, which says what to do.
  if (query.data.projects.length === 0) return <Projects />;
  const data = query.data;
  const base = `/o/${org.slug}/p`;
  const open = data.projects.toSorted((a, b) => b.all - b.done - (a.all - a.done));
  return (
    <div className="grid gap-4 *:min-w-0">
      <Watch org={org.slug} />
      <Tiles data={data} base={base} />
      <div className="grid gap-4 *:min-w-0 xl:grid-cols-[3fr_2fr]">
        <Weeks weeks={data.weeks} />
        <Chart title="Projects" hint="How much of each is finished" table={{ head: ["Project", "Open", "In progress", "Finished"], rows: open.map((one) => [one.name, one.all - one.done, one.active, one.done]) }}>
          <Rows items={open.map((one) => ({ label: one.name, value: one.done, note: [`${plural(one.all - one.done, "open item")}`, one.active > 0 && `${one.active} in progress`, one.bugs > 0 && plural(one.bugs, "bug")].filter(Boolean).join(", "), to: `${base}/${one.key}/dashboard` }))} of={open.map((one) => one.all)} limit={5} format={String} />
        </Chart>
      </div>
      <div className="grid gap-4 *:min-w-0 lg:grid-cols-2 xl:grid-cols-3">
        <Box title="Yours to do" aside={data.mine.count > data.mine.items.length ? `${data.mine.items.length} of ${data.mine.count}` : data.mine.count || ""}>
          <Items items={data.mine.items} base={base} empty="Nothing is assigned to you." note={(one) => one.state} />
        </Box>
        <Sprints sprints={data.sprints} base={base} today={today} />
        <Box title="Not touched for two weeks" aside={data.still.count || ""}>
          <Items items={data.still.items} base={base} empty="Whatever is in progress moves on." note={(one) => `${one.state}, last changed ${formatAgo(one.updated_at)}`} />
        </Box>
        <Chart title="Who has how much" hint="Open items by person" table={{ head: ["Person", "Open", "In progress"], rows: data.people.map((one) => [one.name, one.n, one.active]) }}>
          {data.people.length === 0 ? <NoData>Nothing is assigned to anyone.</NoData> : <Rows items={data.people.map((one) => ({ label: one.name, value: one.n, note: one.active > 0 ? `${one.active} in progress` : undefined, to: `${base}/${one.project}/${queriesWith("assignee", one.id)}` }))} limit={6} format={String} />}
        </Chart>
        <Builds data={data} base={base} />
        <Chart title="Open pull requests" hint="By project" table={{ head: ["Project", "Open", "Wait for you"], rows: data.pulls.map((one) => [one.project, one.n, one.mine]) }}>
          {data.pulls.length === 0 ? <NoData>No pull request is open.</NoData> : <Rows items={data.pulls.map((one) => ({ label: data.projects.find((p) => p.key === one.project)?.name ?? one.project, value: one.n, note: one.mine ? `${one.mine} wait for your review` : undefined, to: `${base}/${one.project}/code` }))} format={String} />}
        </Chart>
      </div>
    </div>
  );
}

function Tiles({ data, base }: { data: Data; base: string }) {
  const sum = (pick: (one: Data["projects"][number]) => number) => data.projects.reduce((all, one) => all + pick(one), 0);
  const [week, before] = [data.weeks.at(-1), data.weeks.at(-2)];
  const most = data.projects.toSorted((a, b) => b.all - b.done - (a.all - a.done))[0]!;
  const pulls = data.pulls.reduce((all, one) => all + one.n, 0);
  const wait = data.pulls.reduce((all, one) => all + one.mine, 0);
  const first = data.mine.items[0];
  return (
    <div className="@container"><div className="grid grid-cols-1 gap-3 *:min-w-0 @md:grid-cols-2 @4xl:grid-cols-4">
      <Stat icon={CircleDotIcon} label="Open items" value={sum((one) => one.all - one.done)} hint={`${sum((one) => one.active)} in progress, ${plural(sum((one) => one.bugs), "bug")}`} to={`${base}/${most.key}/queries`} />
      <Stat icon={UserRoundCheckIcon} label="Assigned to you" value={data.mine.count} loud={data.mine.count > 0} hint={first ? `Next: ${first.title}` : "Nothing at the moment"} to={first && `${base}/${first.project}/board?item=${first.number}`} />
      <Stat icon={CircleCheckBigIcon} label="Finished this week" value={week?.finished ?? 0} hint={before ? `${before.finished} the week before` : undefined} spark={data.weeks.map((one) => one.finished)} />
      {pulls > 0 || data.runs.length > 0
        ? <Stat icon={GitPullRequestIcon} label="Open pull requests" value={pulls} loud={wait > 0} hint={wait ? `${wait} wait for you` : "None waits for you"} to={data.pulls[0] && `${base}/${data.pulls[0].project}/code`} />
        : <Stat icon={HourglassIcon} label="Not touched for two weeks" value={data.still.count} loud={data.still.count > 0} hint="Although it is in progress" to={data.still.items[0] && `${base}/${data.still.items[0].project}/board?item=${data.still.items[0].number}`} />}
    </div></div>
  );
}

/** Whether more is finished than comes in. */
export function Weeks({ weeks, title = "New and finished", plain }: { weeks: Data["weeks"]; title?: string; /** Inside a widget, which has a box of its own. */ plain?: boolean }) {
  const more = weeks.reduce((sum, one) => sum + one.created - one.finished, 0);
  const bars = <Columns items={weeks.map((one) => ({ label: formatDay(one.from), full: span(one.from), value: one.finished }))} beside={weeks.map((one) => one.created)} names={["Finished", "New"]} format={(n) => plural(n, "item")} axis={String} />;
  if (plain) return bars;
  return <Chart title={title} hint={more > 0 ? `${more} more came in than were finished, in twelve weeks` : more < 0 ? `${-more} more were finished than came in, in twelve weeks` : "Items week by week"} table={{ head: ["Week", "Finished", "New"], rows: weeks.map((one) => [span(one.from), one.finished, one.created]) }}>{bars}</Chart>;
}

function Builds({ data, base }: { data: Data; base: string }) {
  const [passed, failed] = data.runs.reduce(([a, b], one) => [a + one.passed, b + one.failed], [0, 0]);
  const to = (pick: "passed" | "failed") => { const one = data.runs.toSorted((a, b) => b[pick] - a[pick])[0]; return one && `${base}/${one.project}/pipelines`; };
  return (
    <Chart title="Builds" hint={passed + failed > 0 ? `${Math.round((passed / (passed + failed)) * 100)}% passed in the last two weeks` : "The last two weeks"} table={{ head: ["Project", "Passed", "Failed"], rows: data.runs.map((one) => [one.project, one.passed, one.failed]) }}>
      {passed + failed === 0 ? <NoData>Nothing was built lately.</NoData> : <Split items={[{ label: "Passed", value: passed, look: "good", to: to("passed") }, { label: "Failed", value: failed, look: "bad", to: to("failed") }]} />}
    </Chart>
  );
}

function Box({ title, aside, children }: { title: string; aside?: ReactNode; children: ReactNode }) {
  return <section aria-label={title} className="flex flex-col rounded-xl border bg-card p-4 text-sm shadow-xs"><div className="mb-3 flex min-h-7 items-center justify-between gap-2"><h2 className="font-semibold">{title}</h2><span className="text-muted-foreground tabular-nums">{aside}</span></div>{children}</section>;
}

function Items({ items, base, empty, note }: { items: OverviewItem[]; base: string; empty: string; note: (one: OverviewItem) => string }) {
  if (items.length === 0) return <NoData>{empty}</NoData>;
  return (
    <ul className="-mx-1.5 grid gap-0.5 *:min-w-0">{items.map((one) => (
      <li key={one.project + one.number}><Link to={`${base}/${one.project}/board?item=${one.number}`} className="group flex items-center gap-2.5 rounded-lg px-1.5 py-1.5 transition-colors outline-none hover:bg-muted/60 focus-visible:ring-3 focus-visible:ring-ring/50">
        <KindIcon kind={one.type} /><span className="min-w-0 flex-1"><span className="block truncate group-hover:text-primary">{one.title}</span><span className="block truncate text-xs text-muted-foreground">{one.project}-{one.number}, {note(one)}</span></span><PriorityIcon priority={one.priority} />
      </Link></li>
    ))}</ul>
  );
}

function Sprints({ sprints, base, today }: { sprints: Data["sprints"]; base: string; today: string }) {
  return (
    <Box title="Sprints that run now" aside={sprints.length || ""}>
      {sprints.length === 0 ? <NoData>No sprint is running.</NoData> : (
        <ul className="-mx-1.5 grid gap-1 *:min-w-0">{sprints.map((one) => {
          const days = (a: string, b: string) => Math.round((parseDay(b).getTime() - parseDay(a).getTime()) / 86_400_000);
          const [gone, whole] = [days(one.start, today) + 1, days(one.start, one.end) + 1];
          const part = one.all ? one.done / one.all : 0;
          const behind = one.all > 0 && part + 0.15 < gone / whole;
          const left = whole - gone;
          return (
            <li key={one.id}><Link to={`${base}/${one.project}/sprints`} className="group grid gap-1.5 rounded-lg px-1.5 py-2 transition-colors outline-none hover:bg-muted/60 focus-visible:ring-3 focus-visible:ring-ring/50">
              <span className="flex items-baseline justify-between gap-3"><span className="min-w-0 truncate group-hover:text-primary"><span className="font-medium">{one.name}</span> <span className="text-muted-foreground">{one.project}</span></span><span className="shrink-0 tabular-nums">{one.done} of {one.all}</span></span>
              <span aria-hidden="true" className="relative block h-2 rounded-full bg-muted"><span className={cn("block h-full rounded-full transition-[width] duration-500", behind ? "bg-amber-400" : "bg-primary/80")} style={{ width: `${part * 100}%` }} /><span className="absolute -inset-y-0.5 w-0.5 rounded-full bg-foreground/50" style={{ left: `${Math.min(100, (gone / whole) * 100)}%` }} /></span>
              <span className="text-xs text-muted-foreground">{left > 0 ? `${plural(left, "day")} left` : "Ends today"}{behind && ", behind the calendar"}</span>
            </Link></li>
          );
        })}</ul>
      )}
    </Box>
  );
}
