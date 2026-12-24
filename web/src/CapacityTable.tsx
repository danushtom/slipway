import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api } from "./api";
import type { Capacity, CapacityPage, Sprint } from "./api";
import { capacityOf, workingDays } from "./capacity";
import { round } from "./charts";
import { Button } from "./components/ui/button";
import { Input } from "./components/ui/input";
import { useProject } from "./data";
import { formatDay, parseDay } from "./dates";
import { useToday } from "./hooks";
import { LineSkeletons } from "./loading";
import { cn } from "./lib/utils";
import { changeNow } from "./pending";
import { ErrorText, Person } from "./ui";

const weekday = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric" });

/** Work given to each person in a sprint, next to what they have time for. */
export function CapacityTable({ sprint }: { sprint: Sprint }) {
  const { project, path, sprints, canEdit } = useProject();
  const client = useQueryClient();
  const today = useToday();
  const queryKey = ["capacity", path, sprint.id];
  const page = useQuery({ queryKey, queryFn: () => api.capacity(path, sprint.id) });
  const save = useMutation({
    scope: { id: `capacity-${sprint.id}` },
    mutationFn: (people: Capacity[]) => api.setCapacity(path, sprint.id, people),
    onMutate: (people) => changeNow<CapacityPage>(client, queryKey, (old) => ({ ...old, people })),
    onError: (error, _people, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => client.invalidateQueries({ queryKey }),
  });
  const before = sprints.filter((s) => s.end < sprint.start).sort((a, b) => b.end.localeCompare(a.end))[0];
  const copy = useMutation({
    mutationFn: () => api.capacity(path, before!.id),
    onSuccess: ({ people }) => {
      const still = people.filter((p) => project.members.some((m) => m.id === p.user_id));
      if (still.length === 0) toast.error(`${before!.name} has no capacity to copy.`);
      else save.mutate(still.map((p) => ({ ...p, days_off: [] })));
    },
    onError: (error) => toast.error(error.message),
  });

  if (page.isError && !page.data) return <ErrorText>{page.error.message}</ErrorText>;
  if (!page.data) return <LineSkeletons />;
  const { people, load } = page.data;
  const days = workingDays(sprint, project.work_days);
  const coming = days.filter((day) => day >= today);
  const running = today >= sprint.start && today <= sprint.end;
  const of = (id: string) => people.find((p) => p.user_id === id);
  const change = (id: string, part: Partial<Capacity>) => {
    // From the newest data, not this render: leaving a field and clicking a day can follow
    // each other faster than the page is drawn again.
    const latest = client.getQueryData<CapacityPage>(queryKey)?.people ?? people;
    const old = latest.find((p) => p.user_id === id) ?? { user_id: id, per_day: 0, days_off: [] };
    save.mutate([...latest.filter((p) => p.user_id !== id), { ...old, ...part }]);
  };
  const rows = project.members.map((member) => {
    const work = load.find((l) => l.user_id === member.id) ?? { points: 0, done_points: 0 };
    return { member, person: of(member.id), total: capacityOf(of(member.id), days), left: capacityOf(of(member.id), coming), assigned: work.points, open: work.points - work.done_points };
  });
  const nobody = load.find((l) => l.user_id === null);
  const sum = (pick: (row: (typeof rows)[number]) => number) => rows.reduce((all, row) => all + pick(row), 0);
  const total = sum((r) => r.total);
  const assigned = sum((r) => r.assigned) + (nobody?.points ?? 0);

  return (
    <section aria-label={`Capacity for ${sprint.name}`} className="grid gap-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <h3 className="font-medium">{total ? `${round(assigned)} of ${round(total)} points of capacity are planned` : "Say how many points each person gets done on a working day"}</h3>
        {total > 0 && assigned > total && <span className="rounded-full bg-red-100 px-2 text-red-800">{round(assigned - total)} too many</span>}
        {canEdit && before && people.length === 0 && <Button variant="outline" size="sm" pending={copy.isPending} onClick={() => copy.mutate()}>Copy from {before.name}</Button>}
      </div>
      <div className="overflow-x-auto">
        <table className="w-full min-w-3xl text-left">
          <thead className="text-muted-foreground"><tr>{["Person", "Points a day", "Days off", "Planned of capacity", ...(running ? ["Still open"] : [])].map((h) => <th key={h} className="py-1.5 pr-4 font-medium">{h}</th>)}</tr></thead>
          <tbody>
            {rows.map(({ member, person, total: room, left, assigned: work, open }) => (
              <tr key={member.id} className="border-t align-middle">
                <td className="py-2 pr-4"><span className="flex items-center gap-2"><Person person={member} />{member.name}</span></td>
                <td className="pr-4">
                  <Input
                    key={person?.per_day} type="number" min={0} max={100} step="any" disabled={!canEdit} className="w-20" aria-label={`Points a day for ${member.name}`} defaultValue={person?.per_day ?? ""} placeholder="0"
                    onBlur={(e) => {
                      const value = e.target.value === "" ? 0 : e.target.valueAsNumber;
                      if (e.target.validity.valid && value !== (person?.per_day ?? 0)) change(member.id, { per_day: value });
                    }}
                  />
                </td>
                <td className="pr-4">
                  <div role="group" aria-label={`Days off for ${member.name}`} className="flex flex-wrap gap-1">
                    {days.slice(0, 31).map((day) => {
                      const off = person?.days_off.includes(day) ?? false;
                      return (
                        <button
                          key={day} type="button" disabled={!canEdit} aria-pressed={off} title={`${formatDay(day)}${off ? ": away" : ""}`} aria-label={`${weekday.format(parseDay(day))}, away`}
                          onClick={() => change(member.id, { days_off: off ? person!.days_off.filter((d) => d !== day) : [...(person?.days_off ?? []), day] })}
                          className={cn("h-6 min-w-7 rounded-md border px-1 text-xs tabular-nums transition duration-150 outline-none enabled:hover:border-foreground/30 enabled:active:scale-95 focus-visible:ring-3 focus-visible:ring-ring/50", off && "border-transparent bg-foreground/80 text-background line-through")}
                        >
                          {parseDay(day).getDate()}
                        </button>
                      );
                    })}
                  </div>
                </td>
                <td className="min-w-44 pr-4"><Meter used={work} room={room} /></td>
                {running && <td className="tabular-nums"><span className={cn(open > left && "font-medium text-red-700")}>{round(open)}</span><span className="text-muted-foreground"> with room for {round(left)}</span></td>}
              </tr>
            ))}
            {nobody && nobody.points > 0 && (
              <tr className="border-t"><td className="py-2 pr-4 text-muted-foreground" colSpan={3}>Not assigned to anyone</td><td className="tabular-nums">{round(nobody.points)}</td>{running && <td className="tabular-nums">{round(nobody.points - nobody.done_points)}</td>}</tr>
            )}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function Meter({ used, room }: { used: number; room: number }) {
  const over = used > room;
  return (
    <span className="grid gap-1 tabular-nums">
      <span>{round(used)} <span className="text-muted-foreground">of {round(room)}</span>{over && <span className="font-medium text-red-700"> ({round(used - room)} over)</span>}</span>
      <span aria-hidden="true" className={cn("h-1.5 overflow-hidden rounded-full", over ? "bg-red-100" : "bg-teal-100")}>
        <span className={cn("block h-full rounded-full transition-[width] duration-300", over ? "bg-red-600" : "bg-teal-600")} style={{ width: `${Math.min(100, room ? (used / room) * 100 : used ? 100 : 0)}%` }} />
      </span>
    </span>
  );
}
