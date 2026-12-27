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
