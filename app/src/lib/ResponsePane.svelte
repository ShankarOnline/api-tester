<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import BodyView from "./BodyView.svelte";
  import type { Exchange } from "./types";

  // The right half of a request editor: the response, its headers, what
  // was sent, and how the checks went.
  let {
    result,
    env = "",
    tab = $bindable("response"),
  }: {
    /** The last response, or why there wasn't one; null before the first send. */
    result: { exchange: Exchange | null; error: string | null } | null;
    env?: string;
    tab?: "response" | "headers" | "sent" | "checks";
  } = $props();

  const x = $derived(result?.exchange ?? null);

  // A filter over a JSON body: kept while requests are sent again, so the
  // same part of each new response shows.
  let filter = $state("");
  let filtered = $state<{ text: string; error: string } | null>(null);
  const isJson = $derived.by(() => {
    if (!x?.body) return false;
    try {
      JSON.parse(x.body);
      return true;
    } catch {
      return false;
    }
  });
  $effect(() => {
    const body = x?.body;
    const query = filter.trim();
    if (!body || !query || !isJson) {
      filtered = null;
      return;
    }
    let stale = false;
    invoke<string>("filter_json", { body, query }).then(
      (text) => !stale && (filtered = { text, error: "" }),
      (e) => !stale && (filtered = { text: "", error: String(e) }),
    );
    return () => {
      stale = true;
    };
  });

  function size(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
  }
  const time = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`);
  const bytes = (s: string) => new TextEncoder().encode(s).length;
</script>

<div class="pane response" aria-live="polite">
  <div class="tabs" role="tablist" aria-label="Response">
    <button type="button" role="tab" aria-selected={tab === "response"} onclick={() => (tab = "response")}>Response</button>
    <button type="button" role="tab" aria-selected={tab === "headers"} onclick={() => (tab = "headers")}>
      Headers{#if x}<sup>{x.headers.length}</sup>{/if}
    </button>
    <button type="button" role="tab" aria-selected={tab === "sent"} onclick={() => (tab = "sent")}>Sent</button>
    <button type="button" role="tab" aria-selected={tab === "checks"} onclick={() => (tab = "checks")}>
      Checks{#if x}<sup class={x.failures.length ? "bad" : "good"}>{x.failures.length ? `${x.failures.length} ✗` : "✓"}</sup>{/if}
    </button>
    <span class="spacer"></span>
    {#if x}
      <span class="stats">
        <strong class={x.status < 400 ? "good" : "bad"}>{x.status} {x.reason}</strong>
        <span>{time(x.ms)}</span>
        <span>{size(bytes(x.body))}</span>
      </span>
    {/if}
  </div>
  <div class="pane-body">
    {#if result?.error}
      <p class="error" role="alert">{result.error}</p>
    {:else if !x}
      <div class="waiting">
        <p>Send the request to see the response{env ? ` (environment: ${env})` : ""}.</p>
        <p class="hint"><kbd>Ctrl</kbd> + <kbd>Enter</kbd> sends · <kbd>Ctrl</kbd> + <kbd>S</kbd> saves</p>
      </div>
    {:else if tab === "response"}
      {#if isJson}
        <div class="filter">
          <input
            type="search"
            bind:value={filter}
            placeholder="Filter: $.items[*].id  or  ..items.id"
            aria-label="Filter the response body"
            aria-invalid={filtered?.error ? "true" : undefined}
            spellcheck="false"
          />
        </div>
      {/if}
      {#if filtered?.error}
        <p class="error" role="alert">{filtered.error}</p>
      {:else}
        <BodyView text={filtered ? filtered.text : x.body} />
      {/if}
    {:else if tab === "headers"}
      <table class="kv"><tbody>{#each x.headers as [k, v], i (i)}<tr><th scope="row">{k}</th><td>{v}</td></tr>{/each}</tbody></table>
    {:else if tab === "sent"}
      <pre class="sent"><strong>{x.method} {x.url}</strong>
{#each x.request_headers as [k, v]}{k}: {v}
{/each}{#if x.request_body !== null}
{x.request_body}{/if}</pre>
    {:else}
      {#if x.failures.length === 0}
        <p class="good-line">✓ All checks passed.</p>
      {:else}
        <ul class="failures">{#each x.failures as f, i (i)}<li>✗ {f}</li>{/each}</ul>
      {/if}
      {#if Object.keys(x.saved).length}
        <h4>Saved</h4>
        <table class="kv"><tbody>{#each Object.entries(x.saved) as [k, v] (k)}<tr><th scope="row">{k}</th><td>{JSON.stringify(v)}</td></tr>{/each}</tbody></table>
      {/if}
      {#if x.logs?.length}
        <h4>Console</h4>
        <pre class="console">{x.logs.join("\n")}</pre>
      {/if}
      {#each x.notes as n, i (i)}<p class="hint">{n}</p>{/each}
    {/if}
  </div>
</div>

<style>
  .pane { min-height: 0; display: flex; flex-direction: column; border-left: 1px solid var(--line); padding-left: 16px; }
  /* The status and timing move under the tabs when there's no room beside them. */
  .tabs { display: flex; align-items: center; gap: 0; border-bottom: 1px solid var(--line); flex-wrap: wrap; min-width: 0; }
  [role="tab"] {
    min-height: 36px; padding: 0 9px; border: none; border-radius: 0; background: none; color: var(--muted);
    box-shadow: inset 0 -2px transparent; white-space: nowrap; flex: none;
  }
  [role="tab"][aria-selected="true"] { color: var(--ink); font-weight: 600; box-shadow: inset 0 -2px var(--accent); }
  sup { margin-left: 3px; font-size: 10px; color: var(--accent); }
  .spacer { flex: 1; }
  .stats { display: flex; flex: none; gap: 10px; align-items: baseline; font-size: 13px; color: var(--muted); padding-right: 4px; white-space: nowrap; }
  .stats strong { font-weight: 700; }
  .good { color: var(--good); }
  .bad { color: var(--bad); }
  sup.good { color: var(--good); }
  sup.bad { color: var(--bad); }
  .pane-body { flex: 1; min-height: 0; overflow: auto; padding: 12px 2px 20px; }
  .filter { margin: 0 0 10px; }
  .filter input { width: 100%; box-sizing: border-box; min-height: 30px; font: 13px var(--mono); }
  .filter input[aria-invalid="true"] { border-color: var(--bad); }
  .waiting { padding: 30px 8px; color: var(--muted); text-align: center; }
  .hint { margin: 8px 0; color: var(--muted); font-size: 13px; }
  h4 { margin: 4px 0 8px; font-size: 13px; font-weight: 600; color: var(--muted); }
  kbd { font: 11px var(--mono); padding: 1px 5px; border: 1px solid var(--line); border-radius: 4px; }
  .error { margin: 0; color: var(--bad); white-space: pre-wrap; }
  .good-line { margin: 0 0 10px; color: var(--good); font-weight: 600; }
  .failures { list-style: none; margin: 0 0 10px; padding: 0; font: 13px var(--mono); color: var(--bad); }
  .failures li { padding: 3px 0; }
  .console { margin: 0 0 10px; padding: 8px 10px; border-radius: 8px; background: var(--tint); font: 12.5px/1.5 var(--mono); white-space: pre-wrap; }
  .sent { margin: 0; font: 13px/1.6 var(--mono); white-space: pre-wrap; word-break: break-word; }
  .kv { width: 100%; border-collapse: collapse; font: 13px var(--mono); }
  .kv th, .kv td { text-align: left; vertical-align: top; padding: 5px 8px; border-bottom: 1px solid var(--line); }
  .kv th { white-space: nowrap; width: 1%; color: var(--muted); font-weight: 600; }
  .kv td { word-break: break-all; }
</style>
