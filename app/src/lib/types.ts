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
}

/** What happened to one test. */
export type Outcome =
  | { kind: "passed"; ms: number }
  | { kind: "failed"; ms: number; failures: string[] }
  /** Not run: needs a variable an earlier test failed to save. */
  | { kind: "skipped"; needs: string };

/** A "test-result" event: one test's result, sent as soon as it is known. */
export interface TestResultEvent {
  path: string;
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
