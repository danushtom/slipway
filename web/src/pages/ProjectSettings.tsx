import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FileUpIcon } from "lucide-react";
import { Suspense, lazy, useState } from "react";
import type { FormEvent } from "react";
import { useNavigate } from "react-router";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { api, projectAt, splitPath } from "../api";
import type { Project, ProjectSummary } from "../api";
import { useProject } from "../data";
import { FieldsEditor } from "../FieldsEditor";
import { ExportButton, download } from "../exporting";
import { Webhooks } from "../Webhooks";
import { WorkflowEditor } from "../WorkflowEditor";
import { useTitle } from "../hooks";
import { changeNow } from "../pending";
import { ConfirmButton, Field, PageHead } from "../ui";

const ItemImport = lazy(() => import("../imports").then((all) => ({ default: all.ItemImport })));

/** 1 January 2024 was a Monday. */
const weekday = new Intl.DateTimeFormat(undefined, { weekday: "short" });

export function ProjectSettings() {
  const { project, path } = useProject();
  const { org } = splitPath(path);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [importing, setImporting] = useState(false);
  const save = useMutation({
    mutationFn: (body: { name?: string; description?: string; work_days?: number[] }) => api.updateProject(path, body),
    onMutate: (body) => changeNow<Project>(client, ["project", path], (old) => ({ ...old, ...body })),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["projects", org] });
      toast.success("Project saved");
    },
    onError: (error, _body, undo) => {
      toast.error(error.message);
      undo?.();
    },
  });
  const remove = useMutation({
    mutationFn: () => api.deleteProject(path),
    onMutate: () => {
      navigate(`/o/${org}`);
      return changeNow<ProjectSummary[]>(client, ["projects", org], (all) => all.filter((p) => p.key !== project.key));
    },
    onSuccess: () => {
      toast.success(`${project.name} deleted`);
      for (const name of ["project", "sprints", "items", "item"]) client.removeQueries({ queryKey: [name, path] });
    },
    onError: (error, _none, undo) => {
      toast.error(error.message);
      undo?.();
    },
    onSettled: () => {
      for (const name of ["projects", "org"]) client.invalidateQueries({ queryKey: [name, org] });
    },
  });
  useTitle("Settings", project.name);

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    save.mutate({ name: String(form.get("name")), description: String(form.get("description")) });
  }

  if (project.role !== "admin") return <p className="text-sm">Only admins can change these settings.</p>;
  return (
    <div className="w-full text-sm">
      <PageHead title="Settings" />
      <form onSubmit={onSubmit} className="grid max-w-md gap-4">
        <Field label="Project name"><Input name="name" defaultValue={project.name} required maxLength={80} /></Field>
        <Field label="Description (optional)"><Textarea name="description" defaultValue={project.description} rows={3} maxLength={500} /></Field>
        <Button type="submit" variant="outline" className="justify-self-start">Save changes</Button>
      </form>
      <section className="mt-10 border-t pt-6">
        <h2 className="text-base font-medium">Working days</h2>
        <p className="mb-3 text-muted-foreground">Capacity counts only these days.</p>
        <div role="group" aria-label="Working days" className="flex flex-wrap gap-1.5">
          {[1, 2, 3, 4, 5, 6, 7].map((day) => {
            const on = project.work_days.includes(day);
            return (
              <Button
                key={day} variant={on ? "default" : "outline"} size="sm" aria-pressed={on} disabled={on && project.work_days.length === 1}
                onClick={() => save.mutate({ work_days: on ? project.work_days.filter((d) => d !== day) : [...project.work_days, day].sort() })}
              >
                {weekday.format(new Date(2024, 0, day))}
              </Button>
            );
          })}
        </div>
      </section>
      <div className="mt-10 border-t pt-6"><WorkflowEditor /></div>
      <div className="mt-10 border-t pt-6"><FieldsEditor /></div>
      <Webhooks />
      <section className="mt-10 grid justify-items-start gap-3 border-t pt-6">
        <h2 className="text-base font-medium">Import and export</h2>
        <p className="max-w-3xl text-muted-foreground">Bring in items from a spreadsheet, Jira or Azure DevOps. Or take everything with you in one ZIP file: items, comments, sprints, tests and results as tables, pages as Markdown, and all attached files. Repositories are taken out with Git.</p>
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" onClick={() => setImporting(true)}><FileUpIcon /> Import items</Button>
          <ExportButton onExport={() => download(`${projectAt(path)}/export`)}>Export everything</ExportButton>
        </div>
        {importing && <Suspense><ItemImport onClose={() => setImporting(false)} /></Suspense>}
      </section>
      <section className="mt-10 grid justify-items-start gap-2 border-t pt-6">
        <h2 className="text-base font-medium">Delete project</h2>
        <p className="text-muted-foreground">Deletes every item, sprint and comment in {project.name} for everyone.</p>
        <ConfirmButton
          label="Delete project" title={`Delete ${project.name}?`} action="Delete project" typeToConfirm={project.key}
          description="All its items, sprints, comments and history are deleted for good. This can't be undone."
          onConfirm={() => remove.mutate()}
        />
      </section>
    </div>
  );
}
