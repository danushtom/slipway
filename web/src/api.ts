export type Role = "viewer" | "member" | "admin";
export type OrgRole = "member" | "admin" | "owner";
export type PlanId = "free" | "team" | "business";

/** A project's full name, such as "acme/WEB". Two organisations can both have a WEB, so the
 *  key alone must never be used to load or cache anything. */
export type ProjectPath = `${string}/${string}`;

export function splitPath(path: ProjectPath) {
  const [org = "", key = ""] = path.split("/");
  return { org, key };
}

export type Kind = "epic" | "feature" | "story" | "bug" | "task";
/** What a state means, whatever the project calls it. */
export type Category = "todo" | "active" | "done";
export type FieldKind = "text" | "number" | "date" | "choice";
export type FieldValue = string | number;

/** A state items can be in, and a column on the board. */
export interface StateDef {
  id: string;
  name: string;
  category: Category;
  icon: string;
  color: string;
  /** The most items the column should hold. */
  limit: number | null;
  /** Ids of the states an item can move to from here. Empty means all of them. */
  next: string[];
}

/** A field a project adds to its items. */
export interface FieldDef {
  id: string;
  name: string;
  kind: FieldKind;
  options: { id: string; name: string }[];
  /** Item types that have it. Empty means all of them. */
  types: Kind[];
  on_card: boolean;
}

export interface User {
  id: string;
  name: string;
  email: string;
  /** Address of the profile photo. It changes whenever the photo does. */
  photo: string | null;
}

/** The signed-in person, with what only concerns them. */
export interface Me extends User {
  verified: boolean;
  mail_me: boolean;
  has_password: boolean;
  /** The date of the terms they agreed to. */
  agreed: string | null;
}

export interface ServerSettings {
  open_sign_up: boolean;
  passwords: boolean;
  /** Name of the other service people can sign in with. */
  sso: string | null;
  mail: boolean;
  /** Address that AI apps connect to. */
  mcp: string;
  /** Who runs the server and since when their terms are valid, where they said so. */
  legal: { name: string; address: string; email: string; officer: string; date: string } | null;
}

export interface Member extends User {
  role: Role;
  /** What they do in the organisation, such as "Developer". */
  position: string;
}

export interface OrgSummary {
  slug: string;
  name: string;
  role: OrgRole;
  plan: PlanId;
}

export interface OrgMember extends User {
  role: OrgRole;
  position: string;
}

export interface Org extends OrgSummary {
  created_at: string;
  members: OrgMember[];
  project_count: number;
  storage_bytes: number;
  /** What every plan allows; null means no limit. */
  plans: { id: PlanId; people: number | null; projects: number | null; storage: number | null; build_minutes: number; builds_at_once: number; /** Of the AI, for each person and month. */ answers: number }[];
  /** The server's own build machines, or null if it has none. */
  build_machines: { enabled: boolean; used_minutes: number } | null;
  plan_changes: boolean;
}

export interface Invitation {
  id: string;
  email: string;
  role: OrgRole;
  position: string;
  invited_by: string;
  expires_at: string;
}

export interface InvitationPreview {
  org_name: string;
  email: string;
  invited_by: string;
}

export interface ProjectSummary {
  key: string;
  name: string;
  description: string;
  role: Role;
}

export interface Project extends ProjectSummary {
  members: Member[];
  states: StateDef[];
  fields: FieldDef[];
  /** Days the team works, 1 being Monday. */
  work_days: number[];
  /** Goes up when states or fields change. */
  rev: number;
}

export type Test = "is" | "is_not" | "contains" | "not_contains" | "min" | "max" | "within" | "empty" | "not_empty";

export interface Condition {
  field: string;
  test: Test;
  values: (string | number | null)[];
}

/** What a query looks for. */
export interface Definition {
  match: "all" | "any";
  conditions: Condition[];
  sort: { field: string; descending: boolean } | null;
}

/** An item whose title is much like another. */
export type SimilarItem = Pick<Item, "number" | "type" | "title" | "state"> & { category: Category };
export interface SavedQuery {
  id: string;
  name: string;
  shared: boolean;
  owner_id: string;
  owner_name: string;
  definition: Definition;
}

export type WidgetKind = "count" | "breakdown" | "list" | "burndown" | "velocity" | "flow";
export interface FlowWeek { /** Its Monday. */ from: string; created: number; finished: number }
export interface OverviewItem { project: string; number: number; type: Kind; title: string; priority: number; state: string; category: "todo" | "active" | "done"; updated_at: string }
/** How all projects that someone can open are doing. */
export interface Overview {
  projects: { key: string; name: string; all: number; done: number; active: number; bugs: number }[]; weeks: FlowWeek[];
  people: { id: string; name: string; photo: string | null; n: number; active: number; /** Where they have most to do. */ project: string }[];
  sprints: { id: string; project: string; name: string; goal: string; start: string; end: string; all: number; done: number }[];
  mine: { count: number; items: OverviewItem[] }; still: { count: number; items: OverviewItem[] };
  runs: { project: string; passed: number; failed: number }[]; pulls: { project: string; n: number; /** Reviews that whoever looks has not given yet. */ mine: number }[];
}

export interface Widget {
  id: string;
  kind: WidgetKind;
  title: string;
  wide: boolean;
  /** Items to look at. Without one, all that are not finished. */
  query_id: string | null;
  /** For a breakdown: the field to count by. */
  by: string | null;
  measure: "items" | "points";
}

export interface Dashboard {
  id: string;
  name: string;
  widgets: Widget[];
  rev: number;
}

/** Items that share one value of a field. */
export interface Group {
  value: string | number | null;
  items: number;
  points: number;
}

export interface Capacity {
  user_id: string;
  per_day: number;
  days_off: string[];
}

export interface CapacityPage {
  people: Capacity[];
  load: { user_id: string | null; items: number; points: number; done_points: number }[];
}

export interface SprintResult {
  sprint_id: string;
  name: string;
  start: string;
  end: string;
  planned_items: number;
  planned_points: number;
  done_items: number;
  done_points: number;
}

export interface Sprint {
  id: string;
  name: string;
  goal: string;
  start: string;
  end: string;
}

export interface Item {
  number: number;
  type: Kind;
  title: string;
  state: string;
  priority: number;
  points: number | null;
  assignee_id: string | null;
  parent: number | null;
  sprint_id: string | null;
  tags: string[];
  /** Values of the project's own fields, by field id. */
  fields: Record<string, FieldValue>;
  rank: number;
  rev: number;
  created_at: string;
  updated_at: string;
  attachment_count: number;
  /** Lists only. */
  child_count?: number;
}

export interface ItemDetail extends Item {
  description: string;
  parent_item: Pick<Item, "number" | "type" | "title"> | null;
  /** Whether you hear about comments and moves. */
  following: boolean;
}

export interface Comment {
  id: string;
  author_id: string;
  author_name: string;
  body: string;
  /** Ids of the people named in it. */
  mentions: string[];
  attachments: Attachment[];
  created_at: string;
}

export interface Attachment {
  id: string;
  name: string;
  size: number;
  is_image: boolean;
  /** The comment it was sent with, if any. */
  comment_id: string | null;
  uploaded_by: string;
  created_at: string;
}

export interface AccessToken {
  id: string;
  name: string;
  can_write: boolean;
  created_at: string;
  last_used_at: string | null;
  expires_at: string | null;
}

export interface Notification {
  id: string;
  path: ProjectPath;
  number: number;
  title: string;
  reason: "assigned" | "mentioned" | "commented" | "moved" | "review" | "approved" | "waiting" | "merged" | "closed" | "failed" | "approval";
  /** Set when it is about something other than a work item: its name, and its page within
   *  the project. */
  label: string | null;
  link: string | null;
  /** The comment, or the state an item moved to. */
  detail: string | null;
  actor_name: string;
  actor_photo: string | null;
  read: boolean;
  created_at: string;
}

/** How much a sprint's totals changed on one day. */
export interface DayChange {
  day: string;
  items: number;
  points: number;
  done_items: number;
  done_points: number;
}

export interface Activity {
  id: string;
  actor_name: string;
  at: string;
  changes: { field: string; from: string | null; to: string | null }[];
}

export interface Page<T> {
  items: T[];
  /** Fetches the page that follows; null on the last one. */
  next: string | null;
}

/** The totals cover all pages and come with the first one only. */
export interface ItemPage extends Page<Item> {
  total?: number;
  points?: number;
}

export interface NotificationPage extends Page<Notification> {
  /** All unread ones, not only this page's. Comes with the first page only. */
  unread?: number;
}

export interface SprintProgress {
  sprint_id: string;
  total: number;
  done: number;
}

export type ItemFields = Pick<
  ItemDetail,
  | "type" | "title" | "description" | "state" | "priority"
  | "points" | "assignee_id" | "parent" | "sprint_id" | "tags"
> & {
  /** Only the fields named here change; null clears one. */
  fields: Record<string, FieldValue | null>;
  /** Ids of the people the description names. */
  mentions?: string[];
};

export interface Filters {
  q?: string;
  type?: string;
  assignee?: string;
  sprint?: string;
  state?: string;
  /** An item number, or "none" for the top level. */
  parent?: string;
}

/** Where to put an item. With neither neighbour it goes last. */
export interface Beside {
  before?: number;
  after?: number;
}

export class ApiError extends Error {
  constructor(public status: number, message: string, public code: string | null = null) {
    super(message);
  }
}

export async function request<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const file = body instanceof Blob;
  let response: Response;
  try {
    response = await fetch(`/api${path}`, {
      method,
      headers: body === undefined || file ? undefined : { "Content-Type": "application/json" },
      body: body === undefined || file ? body : JSON.stringify(body),
      signal,
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new ApiError(0, "Can't reach the server. Check that it is running.");
  }
  if (response.status === 204) return undefined as T;
  const data = await response.json().catch(() => null);
  if (!response.ok) {
    throw new ApiError(response.status, data?.error ?? `The server replied with ${response.status}.`, data?.code ?? null);
  }
  return data as T;
}

export function query(values: object) {
  const params = new URLSearchParams();
  for (const [name, value] of Object.entries(values)) if (value) params.set(name, String(value));
  return params.size ? `?${params}` : "";
}

const orgAt = (slug: string) => `/orgs/${encodeURIComponent(slug)}`;

export function projectAt(path: ProjectPath) {
  const { org, key } = splitPath(path);
  return `${orgAt(org)}/projects/${encodeURIComponent(key)}`;
}

export const api = {
  me: () => request<Me>("GET", "/me"),
  settings: () => request<ServerSettings>("GET", "/settings"),
  forgotPassword: (email: string) => request<void>("POST", "/auth/forgot", { email }),
  resetPassword: (body: { token: string; password: string }) => request<Me>("POST", "/auth/reset", body),
  confirmEmail: (token: string) => request<void>("POST", "/auth/confirm", { token }),
  sendConfirmation: () => request<void>("POST", "/me/confirm"),
  updateMe: (body: { name?: string; mail_me?: boolean }) => request<Me>("PATCH", "/me", body),
  signUp: (body: { name: string; email: string; password: string; invitation?: string; agreed?: string }) =>
    request<Me>("POST", "/auth/signup", body),
  signIn: (body: { email: string; password: string }) => request<Me>("POST", "/auth/login", body),
  signOut: () => request<void>("POST", "/auth/logout"),
  changePassword: (body: { current: string; new: string; everything: boolean }) => request<void>("POST", "/me/password", body),
  tokens: () => request<AccessToken[]>("GET", "/me/tokens"),
  createToken: (body: { name: string; can_write: boolean; days: number | null }) => request<AccessToken & { token: string }>("POST", "/me/tokens", body),
  deleteToken: (id: string) => request<void>("DELETE", `/me/tokens/${id}`),
  uploadPhoto: (photo: Blob) => request<Me>("PUT", "/me/photo", photo),
  removePhoto: () => request<Me>("DELETE", "/me/photo"),

  orgs: () => request<OrgSummary[]>("GET", "/orgs"),
  createOrg: (body: { name: string; slug: string }) => request<Org>("POST", "/orgs", body),
  org: (slug: string) => request<Org>("GET", orgAt(slug)),
  renameOrg: (slug: string, name: string) => request<Org>("PATCH", orgAt(slug), { name }),
  deleteOrg: (slug: string) => request<void>("DELETE", orgAt(slug)),
  changePlan: (slug: string, plan: PlanId) => request<Org>("PUT", `${orgAt(slug)}/plan`, { plan }),
  useBuildMachines: (slug: string, enabled: boolean) => request<Org>("PUT", `${orgAt(slug)}/build-machines`, { enabled }),
  changeOrgMember: (slug: string, id: string, change: { role?: OrgRole; position?: string }) => request<Org>("PATCH", `${orgAt(slug)}/members/${id}`, change),
  removeOrgMember: (slug: string, id: string) => request<void>("DELETE", `${orgAt(slug)}/members/${id}`),
  invitations: (slug: string) => request<Invitation[]>("GET", `${orgAt(slug)}/invitations`),
  invite: (slug: string, body: { email: string; role: OrgRole; position?: string }) =>
    request<Invitation & { token: string; mailed: boolean }>("POST", `${orgAt(slug)}/invitations`, body),
  revokeInvitation: (slug: string, id: string) => request<void>("DELETE", `${orgAt(slug)}/invitations/${id}`),
  invitation: (token: string) => request<InvitationPreview>("GET", `/invitations/${encodeURIComponent(token)}`),
  acceptInvitation: (token: string) => request<{ slug: string }>("POST", `/invitations/${encodeURIComponent(token)}/accept`),

  projects: (slug: string) => request<ProjectSummary[]>("GET", `${orgAt(slug)}/projects`),
  createProject: (slug: string, body: { key: string; name: string; description: string }) =>
    request<Project>("POST", `${orgAt(slug)}/projects`, body),
  project: (path: ProjectPath) => request<Project>("GET", projectAt(path)),
  updateProject: (path: ProjectPath, body: { name?: string; description?: string; work_days?: number[] }) => request<Project>("PATCH", projectAt(path), body),
  setStates: (path: ProjectPath, body: { rev: number; states: StateDef[]; moved: Record<string, string> }) =>
    request<Project>("PUT", `${projectAt(path)}/states`, body),
  setFields: (path: ProjectPath, body: { rev: number; fields: FieldDef[] }) => request<Project>("PUT", `${projectAt(path)}/fields`, body),
  queries: (path: ProjectPath) => request<SavedQuery[]>("GET", `${projectAt(path)}/queries`),
  createQuery: (path: ProjectPath, body: Pick<SavedQuery, "name" | "shared" | "definition">) =>
    request<SavedQuery>("POST", `${projectAt(path)}/queries`, body),
  updateQuery: (path: ProjectPath, id: string, body: Pick<SavedQuery, "name" | "shared" | "definition">) =>
    request<SavedQuery>("PUT", `${projectAt(path)}/queries/${id}`, body),
  deleteQuery: (path: ProjectPath, id: string) => request<void>("DELETE", `${projectAt(path)}/queries/${id}`),
  search: (path: ProjectPath, body: { definition: Definition; today: string; tz: string; after: string | null; limit?: number }, signal?: AbortSignal) =>
    request<ItemPage>("POST", `${projectAt(path)}/search`, body, signal),
  breakdown: (path: ProjectPath, body: { definition: Definition; today: string; tz: string; by: string }) =>
    request<Group[]>("POST", `${projectAt(path)}/breakdown`, body),
  overview: (org: string, today: string, tz: string) => request<Overview>("GET", `/orgs/${encodeURIComponent(org)}/overview?${new URLSearchParams({ today, tz })}`),
  flow: (path: ProjectPath, today: string, tz: string) => request<FlowWeek[]>("GET", `${projectAt(path)}/flow?${new URLSearchParams({ today, tz })}`),
  dashboards: (path: ProjectPath) => request<Dashboard[]>("GET", `${projectAt(path)}/dashboards`),
  createDashboard: (path: ProjectPath, body: Pick<Dashboard, "name" | "widgets">) =>
    request<Dashboard>("POST", `${projectAt(path)}/dashboards`, body),
  updateDashboard: (path: ProjectPath, { id, ...body }: Dashboard) => request<Dashboard>("PUT", `${projectAt(path)}/dashboards/${id}`, body),
  deleteDashboard: (path: ProjectPath, id: string) => request<void>("DELETE", `${projectAt(path)}/dashboards/${id}`),
  capacity: (path: ProjectPath, sprint: string) => request<CapacityPage>("GET", `${projectAt(path)}/sprints/${sprint}/capacity`),
  setCapacity: (path: ProjectPath, sprint: string, people: Capacity[]) =>
    request<CapacityPage>("PUT", `${projectAt(path)}/sprints/${sprint}/capacity`, { people }),
  velocity: (path: ProjectPath, today: string, tz: string) =>
    request<SprintResult[]>("GET", `${projectAt(path)}/sprints/velocity${query({ today, tz })}`),
  deleteProject: (path: ProjectPath) => request<void>("DELETE", projectAt(path)),
  addMember: (path: ProjectPath, body: { user_id: string; role: Role }) =>
    request<Project>("POST", `${projectAt(path)}/members`, body),
  changeRole: (path: ProjectPath, id: string, role: Role) =>
    request<Project>("PATCH", `${projectAt(path)}/members/${id}`, { role }),
  removeMember: (path: ProjectPath, id: string) =>
    request<Project>("DELETE", `${projectAt(path)}/members/${id}`),

  sprints: (path: ProjectPath) => request<Sprint[]>("GET", `${projectAt(path)}/sprints`),
  sprintProgress: (path: ProjectPath) => request<SprintProgress[]>("GET", `${projectAt(path)}/sprints/progress`),
  createSprint: (path: ProjectPath, body: Omit<Sprint, "id">) =>
    request<Sprint>("POST", `${projectAt(path)}/sprints`, body),
  updateSprint: (path: ProjectPath, { id, ...body }: Sprint) =>
    request<Sprint>("PATCH", `${projectAt(path)}/sprints/${id}`, body),
  deleteSprint: (path: ProjectPath, id: string) =>
    request<void>("DELETE", `${projectAt(path)}/sprints/${id}`),

  items: (path: ProjectPath, filters: Filters, after: string | null, signal?: AbortSignal) =>
    request<ItemPage>("GET", `${projectAt(path)}/items${query({ ...filters, after })}`, undefined, signal),
  item: (path: ProjectPath, number: number) =>
    request<ItemDetail>("GET", `${projectAt(path)}/items/${number}`),
  similar: (path: ProjectPath, title: string) => request<SimilarItem[]>("GET", `${projectAt(path)}/items/similar?title=${encodeURIComponent(title)}`),
  createItem: (path: ProjectPath, body: Partial<ItemFields> & Pick<ItemFields, "type" | "title">) =>
    request<Item>("POST", `${projectAt(path)}/items`, body),
  updateItem: (path: ProjectPath, number: number, body: Partial<ItemFields> & { rev: number }) =>
    request<ItemDetail>("PATCH", `${projectAt(path)}/items/${number}`, body),
  moveItem: (path: ProjectPath, number: number, body: { state: string } & Beside) =>
    request<Item>("POST", `${projectAt(path)}/items/${number}/move`, body),
  deleteItem: (path: ProjectPath, number: number) =>
    request<void>("DELETE", `${projectAt(path)}/items/${number}`),
  comments: (path: ProjectPath, number: number, after: string | null) =>
    request<Page<Comment>>("GET", `${projectAt(path)}/items/${number}/comments${query({ after })}`),
  activity: (path: ProjectPath, number: number, after: string | null) =>
    request<Page<Activity>>("GET", `${projectAt(path)}/items/${number}/activity${query({ after })}`),
  comment: (path: ProjectPath, number: number, body: { body: string; mentions: string[]; attachments: string[] }) =>
    request<Comment>("POST", `${projectAt(path)}/items/${number}/comments`, body),
  follow: (path: ProjectPath, number: number, following: boolean) =>
    request<void>(following ? "PUT" : "DELETE", `${projectAt(path)}/items/${number}/follow`),
  attachments: (path: ProjectPath, number: number) => request<Attachment[]>("GET", `${projectAt(path)}/items/${number}/attachments`),
  deleteAttachment: (path: ProjectPath, id: string) => request<void>("DELETE", `${projectAt(path)}/attachments/${id}`),
  burndown: (path: ProjectPath, sprint: string, tz: string) =>
    request<DayChange[]>("GET", `${projectAt(path)}/sprints/${sprint}/burndown${query({ tz })}`),

  notifications: (after: string | null) => request<NotificationPage>("GET", `/notifications${query({ after })}`),
  markRead: (ids?: string[]) => request<void>("POST", "/notifications/read", { ids }),
};

export const attachmentUrl = (path: ProjectPath, id: string) => `/api${projectAt(path)}/attachments/${id}`;

/** Uploads a file. This is the older way of sending requests because `fetch` cannot report
 *  how far an upload has come. */
export function uploadFile(path: ProjectPath, number: number, file: File, onProgress?: (part: number) => void) {
  return new Promise<Attachment>((resolve, reject) => {
    const request = new XMLHttpRequest();
    request.open("POST", `/api${projectAt(path)}/items/${number}/attachments${query({ name: file.name })}`);
    request.responseType = "json";
    request.upload.onprogress = (event) => onProgress?.(event.loaded / Math.max(1, event.total));
    request.onerror = () => reject(new ApiError(0, "The upload was interrupted. Check your connection."));
    request.onload = () => {
      if (request.status === 201) resolve(request.response as Attachment);
      else reject(new ApiError(request.status, request.response?.error ?? `The server replied with ${request.status}.`, request.response?.code));
    };
    request.send(file);
  });
}
