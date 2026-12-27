<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import type { Scheme, Webhook } from "./lib/types";
  import WebhookList from "./lib/WebhookList.svelte";
  import WebhookDetail from "./lib/WebhookDetail.svelte";
  import ReplayPanel from "./lib/ReplayPanel.svelte";

  let host = $state("127.0.0.1");
  let port = $state(7878);
  /** The catcher's URL while it runs. */
  let url = $state<string | null>(null);
  let busy = $state(false);
  let message = $state<{ text: string; bad: boolean } | null>(null);

  /** Newest first. */
  let webhooks = $state<Webhook[]>([]);
  let selectedId = $state<number | null>(null);
  let filter = $state("");

  // Replay settings, shared by every webhook. The URL and scheme are
  // remembered between runs; the secret never leaves memory.
  let replayTarget = $state(localStorage.getItem("replayTarget") ?? "");
  let replayScheme = $state<Scheme>((localStorage.getItem("replayScheme") as Scheme | null) ?? "");
  let replaySecret = $state("");
  $effect(() => localStorage.setItem("replayTarget", replayTarget));
  $effect(() => localStorage.setItem("replayScheme", replayScheme));

  const shown = $derived(
    filter.trim()
      ? webhooks.filter((w) =>
          `${w.method} ${w.path}`.toLowerCase().includes(filter.trim().toLowerCase()),
        )
      : webhooks,
  );
  const selected = $derived(webhooks.find((w) => w.id === selectedId) ?? null);

  // Webhooks arrive as events from the Rust side while the catcher runs.
  $effect(() => {
    const stopListening = listen<Webhook>("webhook", (event) => {
      webhooks.unshift(event.payload);
      selectedId ??= event.payload.id;
    });
    return () => void stopListening.then((stop) => stop());
  });

  async function start() {
    busy = true;
    try {
      url = await invoke<string>("start_catcher", { host, port, status: 200 });
      message = null;
    } catch (e) {
      message = { text: String(e), bad: true };
    } finally {
      busy = false;
    }
  }

  async function stop() {
    await invoke("stop_catcher");
    url = null;
  }

  async function clear() {
    await invoke("clear");
    webhooks = [];
    selectedId = null;
  }

  async function save(webhook: Webhook) {
    const dir = await open({ directory: true, title: "Save the fixture in…" });
    if (typeof dir !== "string") return;
    try {
      const path = await invoke<string>("save_fixture", { id: webhook.id, dir });
      message = { text: `Saved as ${path}`, bad: false };
    } catch (e) {
      message = { text: String(e), bad: true };
    }
  }

  async function copy(text: string) {
    await navigator.clipboard.writeText(text);
    message = { text: "Copied.", bad: false };
  }
</script>

<div class="app">
  <header>
    <div class="brand">
      <svg viewBox="0 0 72 72" width="28" height="28" aria-hidden="true">
        <rect width="72" height="72" rx="16" fill="#4f46e5" />
        <g fill="none" stroke="#fff" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round">
          <rect x="21" y="13" width="30" height="8" rx="3" />
          <path d="M25 21v3a8 8 0 0 0-7 8v19a7 7 0 0 0 7 7h22a7 7 0 0 0 7-7V32a8 8 0 0 0-7-8v-3" />
          <path d="M28 41l6 6 11-12" />
        </g>
      </svg>
      <span>Hermetic</span>
    </div>

    <form class="catcher" onsubmit={(e) => { e.preventDefault(); url ? stop() : start(); }}>
      <label>Host <input bind:value={host} size="11" disabled={!!url} /></label>
      <label>Port <input type="number" bind:value={port} min="0" max="65535" style="width: 84px" disabled={!!url} /></label>
      {#if url}
        <button type="submit">Stop</button>
        <button type="button" class="url" onclick={() => copy(url!)} title="Copy the URL">
          <span class="live" aria-hidden="true"></span><code>{url}</code>
        </button>
      {:else}
        <button type="submit" class="primary" disabled={busy}>Start catching</button>
      {/if}
    </form>
  </header>

  {#if message}
    <p class={["message", { bad: message.bad }]} role="status">
      {message.text}
      <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => (message = null)}>×</button>
    </p>
  {/if}

  <main>
    <section class="list" aria-label="Webhooks">
      <div class="list-tools">
        <input type="search" placeholder="Filter by method or path" bind:value={filter} aria-label="Filter" />
        <button type="button" onclick={clear} disabled={webhooks.length === 0}>Clear</button>
      </div>
      <WebhookList webhooks={shown} {selectedId} onselect={(id) => (selectedId = id)} />
    </section>

    <section class="detail" aria-label="Selected webhook">
      {#if selected}
        <WebhookDetail webhook={selected} onsave={save} oncopy={copy}>
          <ReplayPanel webhook={selected} bind:target={replayTarget} bind:scheme={replayScheme} bind:secret={replaySecret} />
        </WebhookDetail>
      {:else if url}
        <div class="empty">
          <h2>Waiting for webhooks…</h2>
          <p>Point your app at <code>{url}</code>, or try:</p>
          <pre>curl -X POST {url}/hooks/test -H 'content-type: application/json' -d '&#123;"hello":"world"&#125;'</pre>
        </div>
      {:else}
        <div class="empty">
          <h2>Catch your app's webhooks</h2>
          <p>Start catching, then send webhooks to the URL shown. Each one appears here with its headers and body, ready to save as a fixture and replay in tests.</p>
        </div>
      {/if}
    </section>
  </main>
</div>

<style>
  .app { height: 100%; display: flex; flex-direction: column; }
  header {
    display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px;
    padding: 10px 16px; border-bottom: 1px solid var(--line); background: var(--panel);
  }
  .brand { display: flex; align-items: center; gap: 10px; font-weight: 700; font-size: 16px; }
  .catcher { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
  .catcher label { display: flex; align-items: center; gap: 6px; color: var(--muted); }
  .url { display: flex; align-items: center; gap: 8px; }
  .live { width: 8px; height: 8px; border-radius: 50%; background: #12b76a; }
  .message {
    margin: 0; padding: 6px 16px; display: flex; align-items: center; justify-content: space-between; gap: 12px;
    background: var(--tint); border-bottom: 1px solid var(--line);
  }
  .message.bad { color: var(--bad); }
  .dismiss { min-height: 28px; border: none; background: none; font-size: 18px; }
  main { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(260px, 340px) 1fr; }
  .list { display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); }
  .list-tools { display: flex; gap: 8px; padding: 10px; border-bottom: 1px solid var(--line); }
  .list-tools input { flex: 1; min-width: 0; }
  .detail { min-height: 0; overflow: auto; }
  .empty { max-width: 60ch; padding: 48px 32px; color: var(--muted); }
  .empty h2 { color: var(--ink); font-size: 20px; margin: 0 0 8px; }
  .empty pre {
    white-space: pre-wrap; word-break: break-all; padding: 12px; border-radius: 8px;
    background: var(--panel); border: 1px solid var(--line); color: var(--ink);
  }
</style>
