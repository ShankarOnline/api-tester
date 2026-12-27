<script lang="ts">
  import type { Snippet } from "svelte";
  import type { Webhook } from "./types";

  let { webhook, onsave, oncopy, children }: {
    webhook: Webhook;
    onsave: (w: Webhook) => void;
    oncopy: (text: string) => void;
    /** Shown under the title: the replay panel. */
    children?: Snippet;
  } = $props();

  /** Pretty JSON when the body is JSON; otherwise the text as it came. */
  const body = $derived.by(() => {
    if (webhook.bodyText === null) return null;
    try {
      return JSON.stringify(JSON.parse(webhook.bodyText), null, 2);
    } catch {
      return webhook.bodyText;
    }
  });
  const target = $derived(webhook.query ? `${webhook.path}?${webhook.query}` : webhook.path);
</script>

<article>
  <div class="title">
    <h2><span class="method">{webhook.method}</span> <code>{target}</code></h2>
    <div class="actions">
      <button type="button" onclick={() => oncopy(webhook.bodyText ?? "")} disabled={webhook.bodyText === null}>Copy body</button>
      <button type="button" class="primary" onclick={() => onsave(webhook)}>Save as fixture…</button>
    </div>
  </div>
  {#if webhook.receivedMs === null}
    <p class="meta">Fixture <code>{webhook.file}</code></p>
  {:else}
    <p class="meta">From {webhook.from} at {new Date(webhook.receivedMs).toLocaleString()}</p>
  {/if}
  {@render children?.()}

  <h3>Headers <span class="count">{webhook.headers.length}</span></h3>
  <table>
    <tbody>
      {#each webhook.headers as [name, value], i (i)}
        <tr><th scope="row">{name}</th><td>{value}</td></tr>
      {/each}
    </tbody>
  </table>

  <h3>Body <span class="count">{webhook.size} bytes</span></h3>
  {#if body === null}
    <p class="meta">{webhook.size} bytes of binary data. Save it as a fixture to keep it exactly.</p>
  {:else if body === ""}
    <p class="meta">No body.</p>
  {:else}
    <pre>{body}</pre>
  {/if}
</article>

<style>
  article { padding: 20px 24px 32px; }
  .title { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; }
  h2 { margin: 0; font-size: 18px; font-weight: 600; word-break: break-all; }
  .method { font-family: var(--mono); color: var(--accent); }
  .actions { display: flex; gap: 8px; }
  .meta { color: var(--muted); margin: 4px 0 0; }
  h3 { font-size: 12px; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); margin: 24px 0 8px; }
  .count { font-weight: 400; text-transform: none; letter-spacing: 0; }
  table { width: 100%; border-collapse: collapse; font-family: var(--mono); font-size: 13px; }
  th, td { text-align: left; vertical-align: top; padding: 5px 8px; border-bottom: 1px solid var(--line); }
  th { font-weight: 600; white-space: nowrap; width: 1%; color: var(--muted); }
  td { word-break: break-all; }
  pre {
    margin: 0; padding: 14px; border-radius: 10px; background: var(--panel); border: 1px solid var(--line);
    white-space: pre-wrap; word-break: break-word;
  }
</style>
