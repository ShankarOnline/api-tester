<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import type { Folder, Scheme, Webhook } from "./lib/types";
  import WebhookList from "./lib/WebhookList.svelte";
  import WebhookDetail from "./lib/WebhookDetail.svelte";
  import ReplayPanel from "./lib/ReplayPanel.svelte";
  import TestsView from "./lib/TestsView.svelte";
  import CollectionView from "./lib/CollectionView.svelte";
  import About from "./lib/About.svelte";
  import SecretsAsk from "./lib/SecretsAsk.svelte";
  import { asking } from "./lib/secrets.svelte";
  import TextEditor from "./lib/TextEditor.svelte";
  import Help from "./lib/Help.svelte";

  /** Which screen shows: remembered between runs. */
  type Mode = "webhooks" | "tests" | "collections" | "editor" | "help";
  const savedMode = localStorage.getItem("mode");
  let mode = $state<Mode>(savedMode === "tests" || savedMode === "collections" || savedMode === "editor" || savedMode === "help" ? savedMode : "webhooks");
  $effect(() => localStorage.setItem("mode", mode));

  let host = $state("127.0.0.1");
  let port = $state(7878);
  /** The catcher's URL while it runs. */
  let url = $state<string | null>(null);
  let busy = $state(false);
  let message = $state<{ text: string; bad: boolean } | null>(null);

  /** Caught webhooks, newest first. */
  let webhooks = $state<Webhook[]>([]);
  /** The open folder of fixtures (remembered between runs), in file-name order. */
  let folder = $state<string | null>(null);
  let fixtures = $state<Webhook[]>([]);
  /** Which list the left pane shows. */
  let view = $state<"caught" | "fixtures">("caught");
  let selectedId = $state<number | null>(null);
  let filter = $state("");

  // Replay settings, shared by every webhook. The URL and scheme are
  // remembered between runs; the secret never leaves memory.
  let replayTarget = $state(localStorage.getItem("replayTarget") ?? "");
  let replayScheme = $state<Scheme>((localStorage.getItem("replayScheme") as Scheme | null) ?? "");
  let replaySecret = $state("");
  $effect(() => localStorage.setItem("replayTarget", replayTarget));
  $effect(() => localStorage.setItem("replayScheme", replayScheme));

  const listed = $derived(view === "fixtures" ? fixtures : webhooks);
  const shown = $derived(
    filter.trim()
      ? listed.filter((w) =>
          `${w.method} ${w.path} ${w.file ?? ""}`.toLowerCase().includes(filter.trim().toLowerCase()),
        )
      : listed,
  );
  const selected = $derived(
    webhooks.find((w) => w.id === selectedId) ?? fixtures.find((w) => w.id === selectedId) ?? null,
  );
  const folderName = $derived(folder?.split(/[\\/]/).filter(Boolean).pop() ?? "");

  function show(which: "caught" | "fixtures") {
    view = which;
    const list = which === "fixtures" ? fixtures : webhooks;
    if (!list.some((w) => w.id === selectedId)) selectedId = list[0]?.id ?? null;
  }

  /** Opens a folder of fixtures: `dir`, or one picked in a dialog. */
  async function openFolder(dir?: string, quiet = false) {
    dir ??= (await open({ directory: true, title: "Open a folder of fixtures", defaultPath: folder ?? undefined })) ?? undefined;
    if (typeof dir !== "string") return;
    try {
      const loaded = await invoke<Folder>("open_fixtures", { dir });
      folder = dir;
      fixtures = loaded.webhooks;
      localStorage.setItem("fixturesDir", dir);
      if (quiet) return;
      show("fixtures");
      if (loaded.problems.length > 0) {
        const n = loaded.problems.length;
        message = { text: `${n} file${n === 1 ? "" : "s"} could not be read. ${loaded.problems.join(" · ")}`, bad: true };
      } else if (fixtures.length === 0) {
        message = { text: "No fixtures (.toml files) in that folder yet.", bad: false };
      } else {
        message = null;
      }
    } catch (e) {
      if (quiet) localStorage.removeItem("fixturesDir");
      else message = { text: String(e), bad: true };
    }
  }

  async function closeFolder() {
    await invoke("close_fixtures");
    folder = null;
    fixtures = [];
    localStorage.removeItem("fixturesDir");
    show("caught");
  }

  // Reopen last run's folder, without switching to it.
  const lastFolder = localStorage.getItem("fixturesDir");
  if (lastFolder) void openFolder(lastFolder, true);

  // The menu bar's items that the page does (see src-tauri/src/menu.rs).
  let collections: CollectionView;
  let editor: TextEditor;
  let help: Help;
  let showAbout = $state(false);
  /** The editor has unsaved files: quitting asks first (the Rust side
   * only holds the window then). */
  let unsaved = $state(false);
  $effect(() => void invoke("set_unsaved", { unsaved }));
  const quit = () => void invoke("quit");
  $effect(() => {
    const stopListening = listen<string>("menu", (event) => {
      const id = event.payload;
      if (id.startsWith("view:")) mode = id.slice(5) as Mode;
      else if (id.startsWith("doc:")) {
        // A Help menu page: shown from the handbook inside the app.
        mode = "help";
        void help.open(id.slice(4));
      } else if (id === "help:save-handbook") {
        mode = "help";
        void help.saveAll();
      }
      else if (id === "file:open-collection") {
        mode = "collections";
        void collections.openCollection();
      } else if (id === "file:new") {
        mode = "editor";
        editor.newFile();
      } else if (id === "file:open") {
        mode = "editor";
        void editor.openFiles();
      } else if (id === "file:save-as" && mode === "editor") void editor.saveAs();
      else if (id === "file:close" && mode === "editor") editor.close();
      else if (id === "file:quit") {
        mode = "editor";
        editor.quit();
      } else if (id === "file:import") {
        mode = "collections";
        void collections.importCollection();
      } else if (id === "file:save") {
        // The editors save on Ctrl+S: press it for them.
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "s", ctrlKey: true, cancelable: true }));
      } else if (id === "about") showAbout = true;
    });
    return () => void stopListening.then((stop) => stop());
  });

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
    if (webhooks.some((w) => w.id === selectedId)) selectedId = null;
    webhooks = [];
  }

  async function save(webhook: Webhook) {
    const dir = await open({ directory: true, title: "Save the fixture in…", defaultPath: folder ?? undefined });
    if (typeof dir !== "string") return;
    try {
      const path = await invoke<string>("save_fixture", { id: webhook.id, dir });
      // Saved into the open folder: show it there too. Reloading gives new
      // ids, so keep the selection by finding the same webhook again.
      if (dir === folder) {
        const keep = view;
        const wasFixture = webhook.file !== null;
        await openFolder(dir, true);
        view = keep;
        if (wasFixture) selectedId = fixtures.find((f) => f.file === webhook.file)?.id ?? null;
      }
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
      <div class="modes" role="tablist" aria-label="Screen">
        <button type="button" role="tab" aria-selected={mode === "webhooks"} onclick={() => (mode = "webhooks")}>Webhooks</button>
        <button type="button" role="tab" aria-selected={mode === "tests"} onclick={() => (mode = "tests")}>Tests</button>
        <button type="button" role="tab" aria-selected={mode === "collections"} onclick={() => (mode = "collections")}>Collections</button>
        <button type="button" role="tab" aria-selected={mode === "editor"} onclick={() => (mode = "editor")}>Editor</button>
        <button type="button" role="tab" aria-selected={mode === "help"} onclick={() => (mode = "help")}>Help</button>
      </div>
    </div>

    <form class={["catcher", { gone: mode !== "webhooks" }]} onsubmit={(e) => { e.preventDefault(); url ? stop() : start(); }}>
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

  {#if message && mode === "webhooks"}
    <p class={["message", { bad: message.bad }]} role="status">
      {message.text}
      <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => (message = null)}>×</button>
    </p>
  {/if}

  <main class={{ gone: mode !== "webhooks" }}>
    <section class="list" aria-label="Webhooks">
      <div class="tabs">
        <div role="tablist" aria-label="Show">
          <button type="button" role="tab" aria-selected={view === "caught"} onclick={() => show("caught")}>
            Caught <span class="count">{webhooks.length}</span>
          </button>
          {#if folder}
            <button type="button" role="tab" aria-selected={view === "fixtures"} onclick={() => show("fixtures")} title={folder}>
              <span class="folder">{folderName}</span> <span class="count">{fixtures.length}</span>
            </button>
          {/if}
        </div>
        <button type="button" class="open" onclick={() => openFolder()} title="Open a folder of fixtures">Open…</button>
      </div>
      <div class="list-tools">
        <input type="search" placeholder="Filter" bind:value={filter} aria-label="Filter" />
        {#if view === "fixtures"}
          <button type="button" onclick={() => openFolder(folder!)} title="Read the folder again">Reload</button>
          <button type="button" onclick={closeFolder} title="Stop showing this folder (the files stay)">Close</button>
        {:else}
          <button type="button" onclick={clear} disabled={webhooks.length === 0}>Clear</button>
        {/if}
      </div>
      <WebhookList webhooks={shown} {selectedId} onselect={(id) => (selectedId = id)}
        empty={view === "fixtures" ? "No fixtures in this folder." : "No webhooks yet."} />
    </section>

    <section class="detail" aria-label="Selected webhook">
      {#if selected}
        <WebhookDetail webhook={selected} onsave={save} oncopy={copy}>
          <ReplayPanel webhook={selected} bind:target={replayTarget} bind:scheme={replayScheme} bind:secret={replaySecret} />
        </WebhookDetail>
      {:else if view === "fixtures"}
        <div class="empty">
          <h2>Replay a fixture</h2>
          <p>Pick a fixture on the left to see its headers and body and send it to your app again.</p>
        </div>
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
  <!-- Hidden, not removed, so results stay while you look at webhooks. -->
  <TestsView hidden={mode !== "tests"} />
  <CollectionView bind:this={collections} hidden={mode !== "collections"} />
  <TextEditor bind:this={editor} active={mode === "editor"} bind:unsaved onquit={quit} />
  <Help bind:this={help} hidden={mode !== "help"} />
  {#if showAbout}<About onclose={() => (showAbout = false)} />{/if}
  {#if asking.answer}<SecretsAsk />{/if}
</div>

<style>
  .app { height: 100%; display: flex; flex-direction: column; }
  header {
    display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px;
    padding: 10px 16px; border-bottom: 1px solid var(--line); background: var(--panel);
  }
  .brand { display: flex; align-items: center; gap: 10px; font-weight: 700; font-size: 16px; }
  .modes { display: flex; margin-left: 14px; padding: 3px; gap: 2px; border-radius: 9px; background: var(--bg); border: 1px solid var(--line); }
  .modes button { min-height: 28px; padding: 0 12px; border: none; border-radius: 6px; background: none; color: var(--muted); font-weight: 500; }
  .modes button[aria-selected="true"] { background: var(--panel); color: var(--ink); font-weight: 600; box-shadow: 0 1px 2px rgb(0 0 0 / 0.12); }
  .gone { display: none !important; }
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
  .tabs {
    display: flex; align-items: center; justify-content: space-between; gap: 8px;
    padding: 8px 10px 0; border-bottom: 1px solid var(--line);
  }
  [role="tablist"] { display: flex; min-width: 0; }
  [role="tab"] {
    display: flex; align-items: center; gap: 6px; min-width: 0; min-height: 34px; padding: 0 10px;
    border: none; border-radius: 0; background: none; color: var(--muted);
    box-shadow: inset 0 -2px transparent;
  }
  [role="tab"][aria-selected="true"] { color: var(--ink); font-weight: 600; box-shadow: inset 0 -2px var(--accent); }
  .folder { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 18ch; }
  .count { font-size: 12px; color: var(--muted); font-weight: 400; }
  .open { flex: none; min-height: 28px; margin-bottom: 6px; font-size: 13px; }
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
