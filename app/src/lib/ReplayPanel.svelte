<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { ReplayResult, Scheme, Webhook } from "./types";

  // `target`, `scheme` and `secret` belong to the app, so they stay the same
  // as you move between webhooks.
  let {
    webhook,
    target = $bindable(),
    scheme = $bindable(),
    secret = $bindable(),
  }: { webhook: Webhook; target: string; scheme: Scheme; secret: string } = $props();

  let sending = $state(false);
  let result = $state<ReplayResult | null>(null);
  let error = $state<string | null>(null);

  // A result belongs to one webhook: clear it when another is selected.
  $effect(() => {
    webhook.id;
    result = null;
    error = null;
  });

  async function send(event: SubmitEvent) {
    event.preventDefault();
    sending = true;
    error = null;
    try {
      result = await invoke<ReplayResult>("replay", {
        id: webhook.id,
        url: target,
        sign: scheme ? { scheme, secret } : null,
      });
    } catch (e) {
      result = null;
      error = String(e);
    } finally {
      sending = false;
    }
  }

  const ok = $derived(result !== null && result.status >= 200 && result.status < 300);
  const responseBody = $derived.by(() => {
    if (!result || result.bodyText === null) return null;
    try {
      return JSON.stringify(JSON.parse(result.bodyText), null, 2);
    } catch {
      return result.bodyText;
    }
  });
</script>

<section aria-labelledby="replay-title">
  <h3 id="replay-title">Replay</h3>
  <form onsubmit={send}>
    <label class="target">
      <span class="visually-hidden">Send to URL</span>
      <input type="url" bind:value={target} placeholder="http://localhost:3000/webhooks" required spellcheck="false" />
    </label>
    <label>
      <span class="visually-hidden">Signature</span>
      <select bind:value={scheme}>
        <option value="">As recorded</option>
        <option value="stripe">Re-sign: Stripe</option>
        <option value="github">Re-sign: GitHub</option>
        <option value="shopify">Re-sign: Shopify</option>
      </select>
    </label>
    {#if scheme}
      <label>
        <span class="visually-hidden">Signing secret</span>
        <input type="password" bind:value={secret} placeholder="Signing secret" autocomplete="off" required />
      </label>
    {/if}
    <button type="submit" class="primary" disabled={sending}>{sending ? "Sending…" : "Send"}</button>
  </form>
  {#if scheme}
    <p class="hint">The secret stays in this window's memory; it is never saved.</p>
  {/if}

  {#if error}
    <p class="outcome bad" role="alert">{error}</p>
  {:else if result}
    <p class={["outcome", ok ? "good" : "bad"]} role="status">
      <strong>{result.status} {result.reason}</strong> · {result.ms} ms · {result.size} bytes
    </p>
    <details>
      <summary>Response headers and body</summary>
      <table>
        <tbody>
          {#each result.headers as [name, value], i (i)}
            <tr><th scope="row">{name}</th><td>{value}</td></tr>
          {/each}
        </tbody>
      </table>
      {#if responseBody === null}
        <p class="hint">{result.size} bytes of binary data.</p>
      {:else if responseBody !== ""}
        <pre>{responseBody}</pre>
      {/if}
      {#if result.size > 256 * 1024}
        <p class="hint">Showing the first 256 KB.</p>
      {/if}
    </details>
  {/if}
</section>

<style>
  section {
    margin-top: 16px; padding: 14px 16px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel);
  }
  h3 { font-size: 12px; text-transform: uppercase; letter-spacing: .08em; color: var(--muted); margin: 0 0 10px; }
  form { display: flex; flex-wrap: wrap; gap: 8px; }
  .target { flex: 1 1 280px; display: flex; }
  .target input { flex: 1; min-width: 0; font-family: var(--mono); font-size: 13px; }
  select {
    min-height: 32px; padding: 0 8px; border-radius: 8px; border: 1px solid var(--line);
    background: var(--panel); color: inherit; font: inherit;
  }
  .hint { margin: 8px 0 0; color: var(--muted); font-size: 13px; }
  .outcome { margin: 12px 0 0; }
  .outcome.good strong { color: #067647; }
  .outcome.bad, .outcome.bad strong { color: var(--bad); }
  @media (prefers-color-scheme: dark) { .outcome.good strong { color: #75e0a7; } }
  details { margin-top: 8px; }
  summary { cursor: pointer; color: var(--muted); }
  table { width: 100%; border-collapse: collapse; font-family: var(--mono); font-size: 13px; margin-top: 8px; }
  th, td { text-align: left; vertical-align: top; padding: 4px 8px; border-bottom: 1px solid var(--line); }
  th { font-weight: 600; white-space: nowrap; width: 1%; color: var(--muted); }
  td { word-break: break-all; }
  pre {
    margin: 8px 0 0; padding: 12px; border-radius: 8px; background: var(--bg); border: 1px solid var(--line);
    white-space: pre-wrap; word-break: break-word; max-height: 320px; overflow: auto;
  }
  .visually-hidden {
    position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap;
  }
</style>
