/** One webhook the catcher received, as the Rust side sends it. */
export interface Webhook {
  id: number;
  method: string;
  path: string;
  query: string | null;
  headers: [string, string][];
  /** The body as text, or null when it is not text (see `size`). */
  bodyText: string | null;
  size: number;
  from: string;
  /** Milliseconds since 1970. */
  receivedMs: number;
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
