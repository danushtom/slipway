import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BoxIcon, DownloadIcon, PackageIcon } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { projectAt, query as toQuery, request } from "../api";
import type { ProjectPath } from "../api";
import { useProject } from "../data";
import { formatAgo, formatMoment } from "../dates";
import { useReveal, useTitle } from "../hooks";
import { ListSkeletons, LoadMore } from "../loading";
import { formatSize } from "../sizes";
import { TokensDialog } from "../TokensDialog";
import { ConfirmButton, Empty, ErrorText, Modal, PageHead } from "../ui";

interface Version {
  version: string;
  added_by: string;
  created_at: string;
  files: { name: string; size: number; sha256: string }[];
}

interface Package {
  kind: "npm" | "files";
  name: string;
  description: string;
  versions: Version[];
}

const at = (path: ProjectPath) => `${window.location.origin}/api${projectAt(path)}`;

export function Packages() {
  const { path, project } = useProject();
  const [search, setSearch] = useState("");
  const [help, setHelp] = useState(false);
  const packages = useQuery({ queryKey: ["packages", path], queryFn: () => request<Package[]>("GET", `${projectAt(path)}/packages`) });
  const text = search.trim().toLowerCase();
  const { shown, query } = useReveal((packages.data ?? []).filter((p) => p.name.toLowerCase().includes(text)));
  useTitle("Packages", project.name);
  return (
    <div className="text-sm">
      <PageHead title="Packages">
        <div className="flex gap-2">
          {!!packages.data?.length && <Input type="search" aria-label="Search packages" placeholder="Search packages" value={search} onChange={(e) => setSearch(e.target.value)} />}
          <Button variant="outline" onClick={() => setHelp(true)}>How to publish</Button>
        </div>
      </PageHead>
      {packages.isPending && <ListSkeletons />}
      {packages.isError && !packages.data && <ErrorText>{packages.error.message}</ErrorText>}
      {packages.data?.length === 0 && (
        <Empty><span className="grid justify-items-center gap-3"><PackageIcon className="size-8 text-muted-foreground/60" /> Share npm packages and built files within the project. <Button onClick={() => setHelp(true)}>How to publish</Button></span></Empty>
      )}
      {!!packages.data?.length && shown.length === 0 && <Empty>No package matches “{search.trim()}”.</Empty>}
      <ul className="space-y-3">{shown.map((p) => <OnePackage key={`${p.kind}/${p.name}`} pack={p} />)}</ul>
      <LoadMore query={query} skeleton={null} />
      {help && <Modal title="Publish a package" onClose={() => setHelp(false)}><Help /></Modal>}
    </div>
  );
}

function OnePackage({ pack }: { pack: Package }) {
  const { path, project } = useProject();
  const client = useQueryClient();
  const [all, setAll] = useState(false);
  const remove = useMutation({
    mutationFn: (version: string) => request<void>("DELETE", `${projectAt(path)}/packages${toQuery({ name: pack.name, version })}`),
    onSuccess: () => client.invalidateQueries({ queryKey: ["packages", path] }),
    onError: (error) => toast.error(error.message),
  });
  const link = (version: string, file: string) => (pack.kind === "npm" ? `${at(path)}/npm/${encodeURIComponent(pack.name)}/-/${file}` : `${at(path)}/files/${pack.name}/${version}/${file}`);
  return (
    <li className="overflow-hidden rounded-lg border bg-card shadow-xs">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b bg-muted/30 px-3 py-2.5">
        <BoxIcon className="size-4 text-primary" aria-hidden="true" />
        <h2 className="font-medium break-all">{pack.name}</h2>
        <Badge variant="secondary">{pack.kind === "npm" ? "npm" : "Files"}</Badge>
        <span className="min-w-40 flex-1 truncate text-muted-foreground">{pack.description}</span>
        {pack.kind === "npm" && <code className="rounded-md bg-muted px-1.5 py-0.5 text-xs">npm install {pack.name}</code>}
      </div>
      <ul className="divide-y">
        {pack.versions.slice(0, all ? undefined : 3).map((v) => (
          <li key={v.version} className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2">
            <span className="w-28 font-mono text-xs font-medium">{v.version}</span>
            <span className="min-w-40 flex-1 text-xs text-muted-foreground">{v.added_by}, <time dateTime={v.created_at} title={formatMoment(v.created_at)}>{formatAgo(v.created_at)}</time></span>
            {v.files.map((file) => <Button key={file.name} asChild variant="ghost" size="sm"><a href={link(v.version, file.name)} download={file.name} title={`SHA-256 ${file.sha256}`}><DownloadIcon /> {file.name} <span className="text-muted-foreground">{formatSize(file.size)}</span></a></Button>)}
            {project.role === "admin" && <ConfirmButton label="Delete" title={`Delete ${pack.name} ${v.version}?`} action="Delete version" description="Whatever depends on this version can no longer get it. This can't be undone." onConfirm={() => remove.mutate(v.version)} />}
          </li>
        ))}
      </ul>
      {pack.versions.length > 3 && <Button variant="ghost" size="sm" className="m-1.5" onClick={() => setAll(!all)}>{all ? "Show fewer" : `Show all ${pack.versions.length} versions`}</Button>}
    </li>
  );
}

function Help() {
  const { path } = useProject();
  const [tokens, setTokens] = useState(false);
  const scope = `@${path.split("/")[0]}`;
  const base = at(path);
  const box = "overflow-x-auto rounded-lg border bg-muted/50 p-3 font-mono text-xs leading-5";
  return (
    <div className="space-y-4">
      <p className="text-muted-foreground">Programs sign in with one of your access tokens. <button type="button" className="text-primary underline" onClick={() => setTokens(true)}>Your access tokens</button></p>
      <section className="space-y-1.5"><h3 className="font-medium">npm</h3><p>Put this in <code>.npmrc</code>. Packages named {scope}/… then come from here, all others from npm as before.</p>
        <pre className={box}>{`${scope}:registry=${base}/npm/\n${base.replace(/^https?:/, "")}/npm/:_authToken=\${SLIPWAY_TOKEN}`}</pre>
        <p>Then <code>npm publish</code> in a package named {scope}/something.</p>
      </section>
      <section className="space-y-1.5"><h3 className="font-medium">Any other file</h3>
        <pre className={box}>{`curl -H "Authorization: Bearer $SLIPWAY_TOKEN" \\\n  -T app.zip ${base}/files/app/1.0.0/app.zip`}</pre>
        <p>The same address without <code>-T app.zip</code> gets it back.</p>
      </section>
      <p className="text-muted-foreground">In a pipeline, save a token as a secret and use it the same way. A version can't be replaced once it is out.</p>
      {tokens && <TokensDialog onClose={() => setTokens(false)} />}
    </div>
  );
}
