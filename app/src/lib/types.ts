/** A webhook the catcher received or a fixture file holds, as the Rust side sends it. */
export interface Webhook {
  id: number;
  method: string;
  path: string;
  query: string | null;
  headers: [string, string][];
  /** The body as text, or null when it is not text (see `size`). */
  bodyText: string | null;
  size: number;
  /** Who sent it (an IP address), or the fixture's file name. */
  from: string;
  /** When it was caught, in milliseconds since 1970; null for a fixture. */
  receivedMs: number | null;
  /** The fixture file's path; null when caught. */
  file: string | null;
}

/** A folder of fixtures, as `open_fixtures` returns it. */
export interface Folder {
  webhooks: Webhook[];
  /** Files that could not be read, as "name: reason". */
  problems: string[];
}

/** What came back from replaying a webhook. */
export interface ReplayResult {
  status: number;
  /** Like "OK" or "Not Found". */
  reason: string;
  ms: number;
  headers: [string, string][];
  /** At most 256 KB of the body as text, or null when it is not text. */
  bodyText: string | null;
  size: number;
}

/** Signature schemes the Rust side knows; "" means don't sign. */
export type Scheme = "" | "stripe" | "github" | "shopify";

/** A test file before it runs, as `load_test_file` returns it. */
export interface TestFileInfo {
  path: string;
  name: string;
  /** Its tests' names, in order. */
  tests: string[];
  /** Its environments' names. */
  envs: string[];
}

/** What happened to one test. */
export type Outcome =
  | { kind: "passed"; ms: number }
  | { kind: "failed"; ms: number; failures: string[] }
  /** Not run: needs a variable an earlier test failed to save. */
  | { kind: "skipped"; needs: string; why?: string };

/** A "test-result" event: one test's result, sent as soon as it is known. */
export interface TestResultEvent {
  path: string;
  /** Which time through, from 1 (0 when it runs once). */
  iteration: number;
  index: number;
  name: string;
  outcome: Outcome;
}

/** A file's totals, as `run_test_file` returns them. */
export interface Tally {
  passed: number;
  failed: number;
  skipped: number;
}

/** One name = value line: a variable, header, query parameter, check or save. */
export interface Row {
  name: string;
  value: string;
  /** The value is JSON (a number, true, a list…) rather than text. */
  json: boolean;
}

export interface EditEnv {
  name: string;
  vars: Row[];
}

export type BodyKind = "none" | "json" | "text" | "graphql";

/** One request (a `[[test]]`) as the editor shows it. */
export interface EditTest {
  /** Its place in the file when read; null for a new one. */
  orig: number | null;
  name: string;
  /** "" means not set: GET, or the recorded method of a replay. */
  method: string;
  url: string;
  query: Row[];
  headers: Row[];
  body_kind: BodyKind;
  body: string;
  /** The variables of a GraphQL body, as JSON text. */
  graphql_vars: string;
  /** Expected status; "" means not checked. */
  status: string;
  expect_headers: Row[];
  body_contains: string;
  /** JSON Pointer -> expected value. */
  expect_json: Row[];
  /** Variable name -> JSON Pointer. */
  save: Row[];
  /** The mode of the test's `auth` table; "" (or missing) for none. */
  auth_mode?: string;
  /** That mode's fields. */
  auth?: Row[];
  /** Parts the editor leaves as they are, like "webhook". */
  other: string[];
}

/** A whole test file as the editor shows it. */
export interface EditDoc {
  vars: Row[];
  envs: EditEnv[];
  tests: EditTest[];
}

/** A file opened in the editor. */
export interface EditorFile {
  path: string;
  name: string;
  doc: EditDoc;
  /** Why `hermetic test` would not run it as it is. */
  problem: string | null;
  /** The git branch of the repository it is in. */
  branch: string | null;
}

/** One request sent from the editor, and what came back. */
export interface Exchange {
  method: string;
  url: string;
  request_headers: [string, string][];
  request_body: string | null;
  status: number;
  /** Like "OK" or "Not Found". */
  reason: string;
  headers: [string, string][];
  body: string;
  ms: number;
  /** The checks that failed; empty if all passed. */
  failures: string[];
  /** Values `save` picked out of the response. */
  saved: Record<string, unknown>;
  notes: string[];
  /** What its scripts printed (console.log). */
  logs?: string[];
}

/** A row that can be switched off, as in Bruno's tables. */
export interface Kv {
  name: string;
  value: string;
  enabled: boolean;
  /** Bruno's @description, OpenCollection's description. */
  description?: string;
}

/** A Bruno request, with the parts Bruno's tabs show (from bruno_edit.rs). */
export interface BruRequest {
  name: string;
  method: string;
  url: string;
  params: Kv[];
  path_params: Kv[];
  headers: Kv[];
  body_mode: string;
  body: string;
  graphql_vars: string;
  form: Kv[];
  auth_mode: string;
  auth: Kv[];
  vars_pre: Kv[];
  vars_post: Kv[];
  asserts: Kv[];
  script_pre: string;
  script_post: string;
  tests: string;
  docs: string;
}

export interface BruOpened {
  request: BruRequest;
  notes: string[];
  /** More names it can use: a .http file's variables and named requests. */
  known: string[];
}

/** A collection's or folder's shared settings (settings_edit.rs). */
export interface FolderSettings {
  headers: Kv[];
  vars: Kv[];
  auth_mode: string;
  auth: Kv[];
  /** A Hermetic collection's environments. */
  envs: { name: string; vars: Kv[] }[];
}

export interface SettingsOpened {
  file: string;
  /** The collection's own settings rather than a folder's. */
  top: boolean;
  format: "bru" | "yaml" | "toml";
  settings: FolderSettings;
}

/** A folder or request in a Bruno collection. */
export interface CollectionNode {
  name: string;
  path: string;
  kind: "folder" | "request";
  method: string | null;
  children: CollectionNode[];
}

export interface Collection {
  root: string;
  tree: CollectionNode;
  branch: string | null;
  /** Environment name -> its variable names. */
  envs: Record<string, string[]>;
  vars: string[];
  notes: string[];
  /** OpenCollection YAML rather than .bru files. */
  yaml: boolean;
  /** A folder of .http files rather than a Bruno collection. */
  http: boolean;
  /** A Hermetic collection of .toml test files (hermetic.toml). */
  toml: boolean;
}
