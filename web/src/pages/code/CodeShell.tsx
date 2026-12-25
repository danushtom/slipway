import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { DownloadIcon, FolderGit2Icon, PlusIcon } from "lucide-react";
import { useEffect, useState } from "react";
import type { FormEvent } from "react";
import { Navigate, Outlet, useNavigate, useOutletContext, useParams } from "react-router";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { ProjectPath } from "../../api";
import { cloneUrl, code } from "../../code";
import type { Repo } from "../../code";
import { CopyField } from "../../CopyField";
import { useProject } from "../../data";
import { useTitle } from "../../hooks";
import { ListSkeletons } from "../../loading";
import { SearchSelect } from "../../SearchSelect";
import { TabNav } from "../../TabNav";
import { TokensDialog } from "../../TokensDialog";
import { Empty, ErrorText, Field, Modal, PageHead, useCloseModal } from "../../ui";
import { useRepos } from "../../useRepos";

const lastRepo = (path: ProjectPath) => `slipway:repo:${path}`;
const NEW = "+new";

/** The repository whose pages are open. */
export const useRepo = () => useOutletContext<{ repo: Repo }>().repo;

export function useVersions(repo: string) {
  const { path } = useProject();
  return useQuery({ queryKey: ["code", path, repo, "versions"], queryFn: () => code.versions(path, repo) });
}

export function CodeShell() {
  const { path, project, canEdit } = useProject();
  const { repo: name } = useParams();
  const navigate = useNavigate();
  const repos = useRepos();
  const [creating, setCreating] = useState(false);
  const base = `/o/${path.replace("/", "/p/")}/code`;
  const repo = repos.data?.find((r) => r.name === name);
  useTitle(...(repo ? [repo.name] : []), "Code", project.name);
  useEffect(() => {
    if (!repo) return;
    try {
      localStorage.setItem(lastRepo(path), repo.name);
    } catch {
      // Only means that the first repository opens next time.
    }
  }, [path, repo]);

  const dialog = creating && <Modal title="New repository" onClose={() => setCreating(false)}><NewRepoForm onDone={(made) => navigate(`${base}/${made.name}`)} /></Modal>;
  if (repos.isPending) return <ListSkeletons />;
  if (!repos.data) return <ErrorText>{repos.error?.message}</ErrorText>;
  if (!name && repos.data.length > 0) {
    let last: string | null = null;
    try {
      last = localStorage.getItem(lastRepo(path));
    } catch {
      // As above.
    }
    const next = repos.data.find((r) => r.name === last) ?? repos.data[0]!;
    return <Navigate to={`${base}/${next.name}`} replace />;
  }
  if (!name) {
    return (
      <div className="text-sm">
        <PageHead title="Code" />
        <Empty>
          <span className="grid justify-items-center gap-3">
            <FolderGit2Icon className="size-8 text-muted-foreground/60" />
            Keep the project's code here, next to its work items.
            {canEdit && <Button onClick={() => setCreating(true)}>New repository</Button>}
          </span>
        </Empty>
        {dialog}
      </div>
    );
  }
  if (!repo) return <p className="p-8 text-center text-sm">There is no repository {name} in this project.</p>;

  const tabs: [string, string][] = [["files", "Files"], ["commits", "Commits"], ["branches", "Branches"], ["pulls", "Pull requests"]];
  if (project.role === "admin") tabs.push(["settings", "Settings"]);
  return (
    <div className="flex min-h-full flex-col text-sm">
      <div className="mb-4 flex flex-wrap items-center gap-x-5 gap-y-2 border-b">
        <SearchSelect
          label="Repository" growing className="max-w-60 font-medium" value={repo.name}
          onChange={(value) => (value === NEW ? setCreating(true) : navigate(`${base}/${value}`))}
          options={[
            ...repos.data.map((r) => ({ value: r.name, label: r.name, icon: <FolderGit2Icon className="text-muted-foreground" /> })),
            ...(canEdit ? [{ value: NEW, label: "New repository", icon: <PlusIcon /> }] : []),
          ]}
        />
        <TabNav label="Repository" tabs={tabs} base={`${base}/${repo.name}/`} />
        <div className="ml-auto max-sm:ml-0"><CloneButton repo={repo.name} /></div>
      </div>
      <Outlet key={repo.name} context={{ repo }} />
      {dialog}
    </div>
  );
}

function NewRepoForm({ onDone }: { onDone: (repo: Repo) => void }) {
  const { path } = useProject();
  const client = useQueryClient();
  const close = useCloseModal();
  const create = useMutation({
    mutationFn: (body: { name: string; description: string; readme: boolean }) => code.createRepo(path, body),
    onSuccess: (repo) => {
      client.setQueryData<Repo[]>(["repos", path], (all) => [...(all ?? []).filter((r) => r.name !== repo.name), repo].sort((a, b) => a.name.localeCompare(b.name)));
      close();
      onDone(repo);
    },
  });
  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    create.mutate({ name: String(form.get("name")), description: String(form.get("description")), readme: form.has("readme") });
  }
  return (
    <form className="grid gap-4" onSubmit={onSubmit}>
      <Field label="Name"><Input name="name" required maxLength={60} placeholder="website" autoComplete="off" spellCheck={false} /></Field>
      <Field label="Description (optional)"><Input name="description" maxLength={300} /></Field>
      <label className="flex items-center gap-2 text-sm"><input type="checkbox" name="readme" defaultChecked className="size-4 accent-primary" /> Start with a README file. Leave this out to push code you already have.</label>
      {create.isError && <ErrorText>{create.error.message}</ErrorText>}
      <Button type="submit" className="justify-self-end" pending={create.isPending}>Create repository</Button>
    </form>
  );
}

function CloneButton({ repo }: { repo: string }) {
  const { path } = useProject();
  const [tokens, setTokens] = useState(false);
  return (
    <>
      <Popover>
        <PopoverTrigger asChild><Button variant="outline"><DownloadIcon /> Clone</Button></PopoverTrigger>
        <PopoverContent align="end" className="w-96 max-w-[calc(100vw-1rem)] gap-3 p-4">
          <CopyField label="address for Git" value={cloneUrl(path, repo)} />
          <p className="text-muted-foreground">Git asks for a name and password. Use any name, and an access token as the password.</p>
          <Button variant="outline" size="sm" className="justify-self-start" onClick={() => setTokens(true)}>Your access tokens</Button>
        </PopoverContent>
      </Popover>
      {tokens && <TokensDialog onClose={() => setTokens(false)} />}
    </>
  );
}

/** What to do with a repository that has nothing in it yet. */
export function GettingStarted({ repo }: { repo: Repo }) {
  const { path, canEdit } = useProject();
  if (!canEdit) return <Empty>Nothing has been pushed to this repository yet.</Empty>;
  const url = cloneUrl(path, repo.name);
  const command = "overflow-x-auto rounded-lg border bg-muted/50 p-3 font-mono text-xs leading-5";
  return (
    <section className="max-w-2xl space-y-5">
      <div><h2 className="text-base font-medium">This repository is empty</h2><p className="text-muted-foreground">Push code to it from your computer. As the password, Git takes one of your access tokens.</p></div>
      <div className="space-y-1.5"><h3 className="font-medium">Code you already have</h3><pre className={command}>{`git remote add origin ${url}\ngit push -u origin --all`}</pre></div>
      <div className="space-y-1.5"><h3 className="font-medium">Something new</h3><pre className={command}>{`git clone ${url}\ncd ${repo.name}\necho "# ${repo.name}" > README.md\ngit add . && git commit -m "First commit"\ngit push`}</pre></div>
    </section>
  );
}
