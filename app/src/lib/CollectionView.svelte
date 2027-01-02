<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import ApiDiagrams from "./ApiDiagrams.svelte";
  import BruEditor from "./BruEditor.svelte";
  import FolderSettings from "./FolderSettings.svelte";
  import GitPanel from "./GitPanel.svelte";
  import type { Collection, CollectionNode, Outcome, Tally, TestResultEvent } from "./types";

  // A Bruno collection: its folders and requests on the left, the open
  // request (or a run's results) on the right. Everything is the .bru files
  // in the folder, so it's all in git.
  let { hidden = false }: { hidden?: boolean } = $props();

  let collection = $state<Collection | null>(null);
  let openError = $state<string | null>(null);
  /** Folders closed in the tree, by path. */
  let closed = $state<Record<string, boolean>>({});
  /** The request open in the editor, or `settings:` and a folder for a
   * collection's or folder's settings. */
  let current = $state<string | null>(null);
  /** The request to open once the user decides about unsaved changes. */
  let pending = $state<string | null>(null);
  let dirty = $state(false);
  let editor = $state<{ save: () => Promise<boolean> } | null>(null);
  let env = $state(localStorage.getItem("collectionEnv") ?? "");
  $effect(() => localStorage.setItem("collectionEnv", env));
  /** Values saved by responses this session (Vars tab, "from the response"). */
  let session = $state<Record<string, unknown>>({});
  let filter = $state("");
  /** The Git panel is open. */
  let git = $state(false);
  /** The API diagrams window is open. */
  let diagrams = $state(false);
  /** Developer Mode for this collection, on this machine only: a
   * repository can't turn it on for itself. */
  let developer = $state(false);
  $effect(() => {
    developer = !!collection && localStorage.getItem(`developer:${collection.root}`) === "1";
  });
  function setDeveloper(on: boolean) {
    if (!collection) return;
    developer = on;
    if (on) localStorage.setItem(`developer:${collection.root}`, "1");
    else localStorage.removeItem(`developer:${collection.root}`);
  }

  /** A run of a folder or the whole collection. */
  let run = $state<{ path: string; name: string; results: { name: string; outcome: Outcome; iteration?: number }[]; tally: Tally | null; error: string | null } | null>(null);
  let showRun = $state(false);

  let message = $state<{ text: string; bad: boolean } | null>(null);
  let messageTimer: ReturnType<typeof setTimeout> | undefined;
  function notify(text: string, bad = false) {
    message = { text, bad };
    clearTimeout(messageTimer);
    if (!bad) messageTimer = setTimeout(() => (message = null), 3000);
  }

  export async function openCollection(path?: string) {
    if (!path) {
      const picked = await open({ directory: true, title: "Open a collection (a Bruno collection's folder, or a folder of .http files)" });
      if (!picked) return;
      path = picked;
    }
    try {
      collection = await invoke<Collection>("open_collection", { path });
      localStorage.setItem("collection", collection.root);
      openError = null;
      if (env && !(env in collection.envs)) env = "";
      if (current && !current.replace(/^settings:/, "").startsWith(collection.root)) current = null;
    } catch (e) {
      openError = String(e);
      // With a collection open, the empty screen (and its error) isn't shown.
      if (collection) notify(String(e), true);
    }
  }
  /** Makes a collection from a Postman, Insomnia or Hoppscotch
   * collection, a HAR file or an OpenAPI file, in a new folder, and opens
   * it. */
  export async function importCollection() {
    const file = await open({
      title: "Import a Postman, Insomnia or Hoppscotch collection, a HAR file or an OpenAPI file",
      filters: [{ name: "Collections, HAR and OpenAPI", extensions: ["json", "yaml", "yml", "har"] }],
    });
    if (!file) return;
    const parent = await open({ directory: true, title: "Where to make the collection (it gets a folder of its own)" });
    if (!parent) return;
    try {
      const made = await invoke<{ root: string; requests: number; notes: string[] }>("import_collection", { file, parent });
      await openCollection(made.root);
      const more = made.notes.length ? ` (${made.notes.length} things not imported: ${made.notes.join("; ")})` : "";
      notify(`Imported ${made.requests} requests into ${made.root}${more}`, made.notes.length > 0);
    } catch (e) {
      openError = String(e);
      if (collection) notify(String(e), true);
    }
  }

  const remembered = localStorage.getItem("collection");
  if (remembered) void openCollection(remembered);

  /** Reads the tree again, as after a save (a name may have changed). */
  const reload = () => collection && openCollection(collection.root);

  function select(path: string) {
    if (path === current) return;
    if (path === "" && !dirty) {
      current = null;
      return;
    }
    if (dirty) pending = path;
    else {
      current = path;
      showRun = false;
    }
  }

  async function newRequest(dir: string) {
    const name = prompt_name.trim();
    if (!name) return;
    try {
      const path = await invoke<string>("new_bru", { dir, name });
      prompt_name = "";
      adding = null;
      closed[dir] = false;
      await reload();
      select(path);
    } catch (e) {
      notify(String(e), true);
    }
  }
  const SETTINGS = "settings:";
  /** Names of folders whose settings were opened, for the panel's title. */
  let folderNames = $state<Record<string, string>>({});
  const settingsDir = $derived(current?.startsWith(SETTINGS) ? current.slice(SETTINGS.length) : "");
  function openSettings(node: CollectionNode) {
    folderNames[node.path] = node.name;
    select(SETTINGS + node.path);
  }
  /** The folder a new request is being named in. */
  let adding = $state<string | null>(null);
  let prompt_name = $state("");

  /** How folders run (a suite): remembered for each collection. */
  type RunOptions = { bail: boolean; iterations: number; data: string };
  let runOptions = $state<RunOptions>({ bail: false, iterations: 1, data: "" });
  $effect(() => {
    if (!collection) return;
    const saved = localStorage.getItem(`run:${collection.root}`);
    runOptions = saved ? { bail: false, iterations: 1, data: "", ...JSON.parse(saved) } : { bail: false, iterations: 1, data: "" };
  });
  function keepRunOptions() {
    if (collection) localStorage.setItem(`run:${collection.root}`, JSON.stringify(runOptions));
  }
  async function pickData() {
    const file = await open({ title: "A data file: one run per row", filters: [{ name: "CSV or JSON", extensions: ["csv", "json"] }] });
    if (typeof file === "string") {
      runOptions.data = file;
      keepRunOptions();
    }
  }
  let lastRun = $state<CollectionNode | null>(null);

  async function runFolder(node: CollectionNode) {
    if (run && run.tally === null && !run.error) return; // one at a time
    lastRun = node;
    run = { path: node.path, name: node.name, results: [], tally: null, error: null };
    showRun = true;
    try {
      run.tally = await invoke<Tally>("run_test_file", {
        path: node.path,
        env: env || null,
        developer,
        bail: runOptions.bail,
        // With a data file, once per row unless told otherwise.
        iterations: runOptions.iterations > 1 ? runOptions.iterations : runOptions.data ? 0 : 1,
        data: runOptions.data || null,
      });
    } catch (e) {
      run.error = String(e);
    }
  }

  $effect(() => {
    const stop = listen<TestResultEvent>("test-result", ({ payload }) => {
      if (run && payload.path === run.path) run.results.push({ name: payload.name, outcome: payload.outcome, iteration: payload.iteration });
    });
    return () => void stop.then((s) => s());
  });

  /** Variable names the chosen environment and the collection set. */
  const known = $derived(new Set([...(collection?.vars ?? []), ...(collection?.envs[env] ?? [])]));
  const envNames = $derived(collection ? Object.keys(collection.envs) : []);

  function matches(node: CollectionNode, q: string): boolean {
    if (!q) return true;
    if (node.name.toLowerCase().includes(q)) return true;
    return node.children.some((c) => matches(c, q));
  }
  const query = $derived(filter.trim().toLowerCase());
  const running = $derived(run !== null && run.tally === null && run.error === null);
</script>

{#if message}
  <div class={["toast", { bad: message.bad }]} role={message.bad ? "alert" : "status"}>
    <span>{message.text}</span>
    <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => (message = null)}>×</button>
  </div>
{/if}

<div class={["collection", { gone: hidden }]}>
  {#if !collection}
    <div class="empty">
      <h2>Open a collection</h2>
      <p>Pick a Bruno collection's folder (with <code>bruno.json</code> or <code>opencollection.yml</code> in it), a Hermetic collection (with <code>hermetic.toml</code>), or a folder of REST Client <code>.http</code> files. Requests stay in their files: Hermetic edits them in place, so Bruno, your editor and git see the same files.</p>
      <div class="start">
        <button type="button" class="primary" onclick={() => openCollection()}>Open collection…</button>
        <button type="button" onclick={importCollection}>Import Postman or OpenAPI…</button>
      </div>
      {#if openError}<p class="bad" role="alert">{openError}</p>{/if}
    </div>
  {:else}
    <aside aria-label="Collection">
      <div class="side-head">
        <strong title={collection.root}>{collection.tree.name}</strong>
        <span class="head-buttons">
          <button type="button" class="icon" onclick={importCollection} title="Import a Postman collection or an OpenAPI file">Import…</button>
          <button type="button" class="icon" onclick={() => openCollection()} title="Open another collection">Open…</button>
        </span>
      </div>
      <div class="side-tools">
        <input type="search" bind:value={filter} placeholder="Filter requests" aria-label="Filter requests" />
      </div>
      <div class="side-tools">
        {#if collection.branch}
          <button type="button" class="chip" title="Git: changes, commit, pull and push" onclick={() => (git = true)}>
            <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="6" cy="5" r="2" /><circle cx="6" cy="19" r="2" /><circle cx="18" cy="8" r="2" /><path d="M6 7v10M18 10c0 4-6 3-11.5 7" /></g></svg>
            {collection.branch}
          </button>
        {/if}
        <label class="chip env" title={collection.http ? "Environment (http-client.env.json or VS Code settings)" : "Environment (environments/*)"}>
          <span class="visually-hidden">Environment</span>
          <select bind:value={env}>
            <option value="">No environment</option>
            {#each envNames as e (e)}<option value={e}>{e}</option>{/each}
          </select>
        </label>
        <button type="button" class="chip" title="Run the collection and draw diagrams of its API" onclick={() => (diagrams = true)}>Diagrams…</button>
      </div>
      <div class="tree" role="tree" aria-label="Requests">
        {@render folder(collection.tree, 0, true)}
      </div>
      <label class="devmode" title="Developer Mode lets this collection's scripts run external commands (#!python3, #!node…). Scripts otherwise run sandboxed: no files, network or processes. Remembered on this computer only.">
        <input type="checkbox" checked={developer} onchange={(e) => setDeveloper(e.currentTarget.checked)} />
        Developer Mode{#if developer}<span class="warn"> · scripts can run commands</span>{/if}
      </label>
      {#if collection.notes.length}
        <details class="notes">
          <summary>{collection.notes.length} thing{collection.notes.length === 1 ? "" : "s"} Hermetic doesn't run yet</summary>
          <ul>{#each collection.notes as n, i (i)}<li>{n}</li>{/each}</ul>
        </details>
      {/if}
    </aside>

    <div class="main">
      {#if pending}
        <p class="banner" role="alert">
          <span>{current?.startsWith(SETTINGS) ? "These settings have" : "This request has"} unsaved changes.</span>
          <span class="banner-actions">
            <button type="button" class="primary" onclick={async () => { if (await editor?.save()) { current = pending; pending = null; showRun = false; } }}>Save</button>
            <button type="button" onclick={() => { current = pending; pending = null; dirty = false; showRun = false; }}>Discard</button>
            <button type="button" onclick={() => (pending = null)}>Keep editing</button>
          </span>
        </p>
      {/if}
      {#if showRun && run}
        <section class="run" aria-live="polite">
          <div class="run-head">
            <h2>Run: {run.name}</h2>
            {#if run.tally}
              <span class="tally">
                <span class="good">{run.tally.passed} passed</span>
                {#if run.tally.failed}<span class="bad">{run.tally.failed} failed</span>{/if}
                {#if run.tally.skipped}<span>{run.tally.skipped} skipped</span>{/if}
              </span>
            {:else if !run.error}<span class="muted">running…</span>{/if}
            <span class="spacer"></span>
            {#if lastRun}<button type="button" disabled={running} onclick={() => runFolder(lastRun!)}>Run again</button>{/if}
            {#if current}<button type="button" onclick={() => (showRun = false)}>Back to the request</button>{/if}
          </div>
          <div class="run-options" role="group" aria-label="How to run">
            <label><input type="checkbox" bind:checked={runOptions.bail} onchange={keepRunOptions} /> Stop at the first failure</label>
            <label>Times <input type="number" min="1" max="1000" bind:value={runOptions.iterations} onchange={keepRunOptions} /></label>
            <span class="data">
              Data file
              {#if runOptions.data}
                <code title={runOptions.data}>{runOptions.data.split(/[\\/]/).pop()}</code>
                <button type="button" class="mini" aria-label="No data file" onclick={() => { runOptions.data = ""; keepRunOptions(); }}>×</button>
              {:else}
                <button type="button" class="mini" onclick={pickData}>Choose…</button>
              {/if}
            </span>
          </div>
          {#if run.error}<p class="bad" role="alert">{run.error}</p>{/if}
          <ol class="results">
            {#each run.results as r, i (i)}
              {#if r.iteration && r.iteration !== run.results[i - 1]?.iteration}
                <li class="iteration">Time {r.iteration}</li>
              {/if}
              <li class={r.outcome.kind}>
                <span class="mark" aria-hidden="true">{r.outcome.kind === "passed" ? "✓" : r.outcome.kind === "failed" ? "✗" : "–"}</span>
                <span class="rname">{r.name}</span>
                {#if r.outcome.kind !== "skipped"}<span class="ms">{r.outcome.ms} ms</span>{/if}
                {#if r.outcome.kind === "failed"}
                  <ul class="why">{#each r.outcome.failures as f, j (j)}<li>{f}</li>{/each}</ul>
                {:else if r.outcome.kind === "skipped"}
                  <p class="why">Skipped: {r.outcome.why ?? `needs {{${r.outcome.needs}}}`}</p>
                {/if}
              </li>
            {/each}
          </ol>
        </section>
      {:else if current?.startsWith(SETTINGS)}
        {#key current}
          <FolderSettings bind:this={editor} dir={settingsDir} name={folderNames[settingsDir] ?? settingsDir} bind:dirty active={!hidden} onsaved={reload} onmessage={notify}
            onclose={() => select("")} />
        {/key}
      {:else if current}
        {#key current}
          <BruEditor bind:this={editor} path={current} active={!hidden} {env} {known} {developer} bind:session bind:dirty onsaved={reload} onmessage={notify} />
        {/key}
      {:else}
        <div class="empty">
          <p>Pick a request on the left, or run a folder with its ▶ button.</p>
          <p class="muted">Ctrl + Enter sends · Ctrl + S saves</p>
        </div>
      {/if}
    </div>
  {/if}
</div>
<!-- A pull may have changed the files: the tree is read again on close. -->
{#if git && collection}<GitPanel path={collection.root} onclose={() => { git = false; void reload(); }} />{/if}
{#if diagrams && collection}<ApiDiagrams path={collection.root} {env} {developer} onclose={() => (diagrams = false)} />{/if}

{#snippet folder(node: CollectionNode, depth: number, root: boolean)}
  <div class="row folder-row" style:padding-left={`${8 + depth * 14}px`}>
    {#if root}
      <span class="label root">All requests</span>
    {:else}
      <button type="button" class="twisty" role="treeitem" aria-selected="false" aria-expanded={!closed[node.path]}
        onclick={() => (closed[node.path] = !closed[node.path])}>
        <span class="arrow" aria-hidden="true">{closed[node.path] ? "▸" : "▾"}</span>
        <span class="label">{node.name}</span>
      </button>
    {/if}
    <span class="row-actions">
      {#if !collection?.http && !/\.toml$/i.test(node.path)}
        <button type="button" class="mini" title={`Settings of ${root ? "the collection" : node.name}: headers, variables, auth`}
          aria-label={`Settings of ${node.name}`} onclick={() => openSettings(node)}>⚙</button>
      {/if}
      <button type="button" class="mini" title={`New request in ${node.name}`} aria-label={`New request in ${node.name}`}
        onclick={() => { adding = adding === node.path ? null : node.path; prompt_name = ""; }}>+</button>
      <button type="button" class="mini" title={`Run every request in ${root ? "the collection" : node.name}`} aria-label={`Run ${node.name}`}
        disabled={running} onclick={() => runFolder(node)}>▶</button>
    </span>
  </div>
  {#if adding === node.path}
    <form class="add" style:padding-left={`${22 + depth * 14}px`} onsubmit={(e) => { e.preventDefault(); void newRequest(node.path); }}>
      <!-- svelte-ignore a11y_autofocus -->
      <input bind:value={prompt_name} placeholder="Request name" aria-label="New request name" autofocus
        onkeydown={(e) => { if (e.key === "Escape") adding = null; }} />
    </form>
  {/if}
  {#if root || !closed[node.path]}
    {#each node.children as child (child.path)}
      {#if matches(child, query)}
        {#if child.kind === "folder"}
          {@render folder(child, root ? depth : depth + 1, false)}
        {:else}
          <button type="button" role="treeitem" aria-selected={current === child.path}
            class={["row", "request", { current: current === child.path }]}
            style:padding-left={`${(root ? 22 : 36) + depth * 14}px`} onclick={() => select(child.path)} title={child.path}>
            <span class={["method", (child.method ?? "").toLowerCase()]}>{child.method === "DELETE" ? "DEL" : child.method}</span>
            <span class="label">{child.name}</span>
            {#if current === child.path && dirty}<span class="dirty" aria-label="unsaved">●</span>{/if}
          </button>
        {/if}
      {/if}
    {/each}
  {/if}
{/snippet}

<style>
  .start { display: flex; gap: 8px; justify-content: center; flex-wrap: wrap; }
  .head-buttons { display: flex; gap: 4px; }
  .collection { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(230px, 290px) minmax(0, 1fr); }
  .collection.gone { display: none; }
  .collection:not(.gone):has(> .empty) { display: flex; }
  .empty { margin: auto; max-width: 520px; padding: 30px; text-align: center; color: var(--muted); }
  .empty h2 { color: var(--ink); font-size: 18px; }
  aside { min-height: 0; display: flex; flex-direction: column; border-right: 1px solid var(--line); background: var(--panel); }
  .side-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 10px 10px 6px 14px; }
  .side-head strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .side-tools { display: flex; gap: 6px; padding: 0 10px 8px; flex-wrap: wrap; }
  .side-tools input { flex: 1; min-height: 30px; }
  .chip {
    display: inline-flex; align-items: center; gap: 5px; min-height: 30px; padding: 0 8px; max-width: 100%;
    border: 1px solid var(--line); border-radius: 8px; font-size: 12.5px; color: var(--ink);
  }
  .chip svg { color: var(--muted); flex: none; }
  button.chip { background: none; cursor: pointer; }
  button.chip:hover { border-color: var(--accent); }
  .env select { border: none; background: none; color: inherit; font: inherit; min-height: 26px; }
  .tree { flex: 1; min-height: 0; overflow: auto; padding-bottom: 12px; }
  .row { display: flex; align-items: center; gap: 6px; min-height: 30px; padding-right: 6px; }
  .folder-row:hover .row-actions, .folder-row:focus-within .row-actions { opacity: 1; }
  .row-actions { display: flex; gap: 2px; margin-left: auto; opacity: .35; }
  .twisty { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; min-height: 28px; padding: 0; border: none; background: none; text-align: left; font-weight: 600; }
  .arrow { width: 12px; color: var(--muted); flex: none; }
  .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .root { font-size: 12px; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); font-weight: 600; }
  .mini { min-height: 24px; min-width: 24px; padding: 0 5px; border: none; background: none; color: var(--muted); font-size: 12px; }
  .mini:hover { color: var(--accent); }
  .request { width: 100%; border: none; border-radius: 0; background: none; text-align: left; }
  .request:hover { background: var(--tint); }
  .request.current { background: var(--tint); box-shadow: inset 3px 0 var(--accent); }
  .method { flex: none; width: 38px; font: 700 10.5px var(--mono); color: var(--muted); }
  .method.get { color: #067647; } .method.post { color: #b54708; } .method.put, .method.patch { color: #175cd3; } .method.delete { color: var(--bad); }
  @media (prefers-color-scheme: dark) {
    .method.get { color: #75e0a7; } .method.post { color: #fec84b; } .method.put, .method.patch { color: #84caff; }
  }
  .dirty { margin-left: auto; color: var(--accent); font-size: 11px; }
  .add { padding: 2px 10px 4px; }
  .add input { width: 100%; min-height: 28px; }
  .devmode { display: flex; align-items: center; gap: 6px; padding: 6px 12px; border-top: 1px solid var(--line); font-size: 12.5px; color: var(--muted); }
  .devmode input { accent-color: var(--accent); }
  .devmode .warn { color: var(--bad); }
  .notes { margin: 0; padding: 8px 12px; border-top: 1px solid var(--line); font-size: 12.5px; color: var(--muted); max-height: 30%; overflow: auto; }
  .notes ul { margin: 6px 0 0; padding-left: 18px; }
  .main { min-width: 0; min-height: 0; display: flex; flex-direction: column; }
  .banner { margin: 0; padding: 6px 14px; display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; background: var(--tint); border-bottom: 1px solid var(--line); }
  .banner-actions { display: flex; gap: 8px; }
  .run { flex: 1; min-height: 0; overflow: auto; padding: 14px 18px; }
  .run-head { display: flex; align-items: center; gap: 14px; }
  .run-head h2 { margin: 0; font-size: 15px; }
  .tally { display: flex; gap: 10px; font-weight: 600; }
  .spacer { flex: 1; }
  .results { list-style: none; margin: 12px 0 0; padding: 0; }
  .results > li.iteration { display: block; font-weight: 600; color: var(--muted); font-size: 12.5px; text-transform: uppercase; letter-spacing: 0.04em; padding-top: 12px; }
  .run-options { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 18px; margin-top: 10px; color: var(--muted); font-size: 13px; }
  .run-options label, .run-options .data { display: flex; align-items: center; gap: 6px; }
  .run-options input[type="number"] { width: 64px; min-height: 26px; }
  .run-options code { max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .results > li { display: grid; grid-template-columns: 20px 1fr auto; gap: 4px 8px; padding: 6px 4px; border-bottom: 1px solid var(--line); }
  .results .mark { font-weight: 700; }
  .results .passed .mark { color: var(--good); }
  .results .failed .mark { color: var(--bad); }
  .results .skipped { color: var(--muted); }
  .ms { color: var(--muted); font-size: 12.5px; }
  .why { grid-column: 2 / -1; margin: 0; padding: 0; list-style: none; font: 12.5px var(--mono); color: var(--bad); }
  .skipped .why { color: var(--muted); font-family: inherit; }
  .good { color: var(--good); }
  .bad { color: var(--bad); }
  .muted { color: var(--muted); }
  .icon { min-height: 28px; padding: 0 8px; font-size: 13px; }
  .toast {
    position: fixed; z-index: 10; bottom: 18px; left: 50%; transform: translateX(-50%);
    display: flex; align-items: center; gap: 10px; max-width: min(720px, 90vw); padding: 8px 8px 8px 16px;
    border-radius: 10px; background: var(--ink); color: var(--bg); box-shadow: 0 8px 24px rgb(0 0 0 / .25);
  }
  .toast.bad { background: var(--bad); color: #fff; }
  .dismiss { min-height: 26px; padding: 0 6px; border: none; background: none; color: inherit; font-size: 18px; }
  .visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
