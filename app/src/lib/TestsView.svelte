<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import ApiDiagrams from "./ApiDiagrams.svelte";
  import RequestEditor from "./RequestEditor.svelte";
  import type { EditorFile, Outcome, Tally, TestFileInfo, TestResultEvent } from "./types";

  /** A test file in the list, with its last run's results. */
  interface FileState {
    path: string;
    name: string;
    tests: string[];
    /** Its environments' names. */
    envs: string[];
    /** One per test: null until it has run. */
    results: (Outcome | null)[];
    running: boolean;
    tally: Tally | null;
    /** Why it could not be read or run. */
    error: string | null;
  }

  let { hidden = false }: { hidden?: boolean } = $props();

  let files = $state<FileState[]>([]);
  let selectedPath = $state<string | null>(null);
  const selected = $derived(files.find((f) => f.path === selectedPath) ?? null);
  const anyRunning = $derived(files.some((f) => f.running));

  /** The environment files run (and the editor sends) in; "" for none. Remembered. */
  let env = $state(localStorage.getItem("testEnv") ?? "");
  $effect(() => localStorage.setItem("testEnv", env));
  /** Every environment any listed file has. */
  const allEnvs = $derived([...new Set(files.flatMap((f) => f.envs))].sort());
  /** The file open in the editor, if any. */
  let editing = $state<string | null>(null);
  /** The file whose API diagrams are shown, if any. */
  let diagrams = $state<string | null>(null);

  // The list of files is remembered between runs.
  $effect(() => localStorage.setItem("testFiles", JSON.stringify(files.map((f) => f.path))));

  /** Reads a file's tests (again), keeping it in the list even if it fails. */
  async function load(path: string): Promise<FileState> {
    let file = files.find((f) => f.path === path);
    if (!file) {
      const name = path.split(/[\\/]/).pop() ?? path;
      files.push({ path, name, tests: [], envs: [], results: [], running: false, tally: null, error: null });
      file = files[files.length - 1];
    }
    try {
      const info = await invoke<TestFileInfo>("load_test_file", { path, env: env || null });
      file.name = info.name;
      file.envs = info.envs;
      if (info.tests.join("\n") !== file.tests.join("\n")) {
        file.tests = info.tests;
        file.results = info.tests.map(() => null);
        file.tally = null;
      }
      file.error = null;
    } catch (e) {
      file.error = String(e);
    }
    return file;
  }

  async function add() {
    const picked = await open({
      multiple: true,
      title: "Add test files",
      filters: [{ name: "Test files (.toml, .http)", extensions: ["toml", "http", "rest"] }],
    });
    if (!picked) return;
    for (const path of picked) await load(path);
    selectedPath = picked[picked.length - 1];
  }

  function remove(path: string) {
    files = files.filter((f) => f.path !== path);
    if (selectedPath === path) selectedPath = files[0]?.path ?? null;
  }

  async function run(path: string) {
    const file = await load(path); // pick up edits made since it was added
    if (file.error) return;
    file.results = file.tests.map(() => null);
    file.tally = null;
    file.running = true;
    try {
      file.tally = await invoke<Tally>("run_test_file", { path, env: env || null });
    } catch (e) {
      file.error = String(e);
    } finally {
      file.running = false;
    }
  }

  /** A new test file, saved where the user picks, opened in the editor. */
  async function create() {
    const path = await save({
      title: "New test file",
      defaultPath: "api.toml",
      filters: [{ name: "Test files", extensions: ["toml"] }],
    });
    if (!path) return;
    try {
      const file = await invoke<EditorFile>("new_test_file", { path });
      await load(file.path);
      selectedPath = file.path;
      editing = file.path;
    } catch (e) {
      const f = await load(path);
      f.error = String(e);
    }
  }

  async function closeEditor(changed: boolean) {
    const path = editing;
    editing = null;
    if (path && changed) await load(path);
  }

  // Switching environment checks every file's variables again.
  let lastEnv = localStorage.getItem("testEnv") ?? "";
  $effect(() => {
    if (env === lastEnv) return;
    lastEnv = env;
    for (const f of files) {
      f.tally = null;
      f.results = f.tests.map(() => null);
      void load(f.path);
    }
  });

  async function runAll() {
    for (const file of files) await run(file.path);
  }

  // Results arrive one at a time while a file runs.
  $effect(() => {
    const stopListening = listen<TestResultEvent>("test-result", ({ payload }) => {
      const file = files.find((f) => f.path === payload.path);
      if (file) file.results[payload.index] = payload.outcome;
    });
    return () => void stopListening.then((stop) => stop());
  });

  // Files from the last run, read again.
  const remembered: string[] = JSON.parse(localStorage.getItem("testFiles") ?? "[]");
  void (async () => {
    for (const path of remembered) await load(path);
    selectedPath ??= files[0]?.path ?? null;
  })();

  /** The badge after a file's name in the list. */
  function badge(f: FileState): { text: string; tone: "" | "good" | "bad" } {
    if (f.running) return { text: "running…", tone: "" };
    if (f.error) return { text: "error", tone: "bad" };
    if (!f.tally) return { text: `${f.tests.length} test${f.tests.length === 1 ? "" : "s"}`, tone: "" };
    if (f.tally.failed > 0) return { text: `${f.tally.failed} failed`, tone: "bad" };
    return { text: `${f.tally.passed} passed`, tone: "good" };
  }

  /** The selected file's tests, each with its result and whether it is the one running now. */
  const rows = $derived.by(() => {
    if (!selected) return [];
    const f = selected;
    const firstPending = f.results.findIndex((r) => r === null);
    return f.tests.map((name, i) => ({
      name,
      r: f.results[i] ?? null,
      current: f.running && i === firstPending,
    }));
  });

  const totalMs = (f: FileState) =>
    f.results.reduce((sum, r) => sum + (r && r.kind !== "skipped" ? r.ms : 0), 0);
</script>

{#if editing}
  <div class={["editing", { gone: hidden }]}>
    <RequestEditor path={editing} bind:env onclose={closeEditor} active={!hidden} />
  </div>
{/if}
{#if diagrams}<ApiDiagrams path={diagrams} {env} onclose={() => (diagrams = null)} />{/if}
<main class={{ gone: hidden || editing !== null }}>
  <section class="list" aria-label="Test files">
    <div class="tools">
      <button type="button" onclick={add}>Add files…</button>
      <button type="button" onclick={create}>New file…</button>
      <button type="button" class="primary" onclick={runAll} disabled={files.length === 0 || anyRunning}>Run all</button>
    </div>
    <label class="env">
      Environment
      <select bind:value={env} disabled={anyRunning}>
        <option value="">None ([vars] only)</option>
        {#each allEnvs as e (e)}<option value={e}>{e}</option>{/each}
        {#if env && !allEnvs.includes(env)}<option value={env}>{env}</option>{/if}
      </select>
    </label>
    <ul>
      {#each files as f (f.path)}
        <li>
          <button type="button" class={["file", { selected: f.path === selectedPath }]} aria-current={f.path === selectedPath}
            onclick={() => (selectedPath = f.path)} title={f.path}>
            <span class="name">{f.name}</span>
            <span class={["badge", badge(f).tone]}>{badge(f).text}</span>
          </button>
        </li>
      {:else}
        <li class="none">No test files yet.</li>
      {/each}
    </ul>
  </section>

  <section class="detail" aria-label="Selected test file">
    {#if selected}
      <article>
        <div class="title">
          <h2>{selected.name}</h2>
          <div class="actions">
            <button type="button" onclick={() => remove(selected.path)} title="Take it off this list (the file stays)">Remove</button>
            {#if selected.path.endsWith(".toml")}
            <button type="button" onclick={() => (editing = selected.path)} disabled={selected.running}>Edit</button>
          {/if}
            <button type="button" onclick={() => (diagrams = selected.path)} disabled={selected.running}
              title="Run the file and draw diagrams of the API it calls">API diagrams</button>
            <button type="button" class="primary" onclick={() => run(selected.path)} disabled={selected.running}>
              {selected.running ? "Running…" : "Run"}
            </button>
          </div>
        </div>
        <p class="meta"><code>{selected.path}</code></p>

        {#if selected.error}
          <p class="error" role="alert">{selected.error}</p>
        {/if}
        {#if selected.tally}
          <p class={["summary", selected.tally.failed > 0 ? "bad" : "good"]} role="status">
            <strong>{selected.tally.failed > 0 ? `${selected.tally.failed} failed` : "All passed"}</strong>
            · {selected.tally.passed} passed · {selected.tally.failed} failed · {selected.tally.skipped} skipped · {totalMs(selected)} ms
          </p>
        {/if}

        {#if rows.length === 0 && !selected.error}
          <p class="meta">This file has no tests.</p>
        {/if}
        <ol class={["tests", { gone: rows.length === 0 }]}>
          {#each rows as { name, r, current }, i (i)}
            <li class={r?.kind ?? (current ? "current" : "pending")}>
              <span class="icon" aria-hidden="true">
                {#if r?.kind === "passed"}✓{:else if r?.kind === "failed"}✗{:else if r?.kind === "skipped"}–{:else if current}●{:else}○{/if}
              </span>
              <span class="test-name">{name}</span>
              <span class="ms">
                {#if r && r.kind !== "skipped"}{r.ms} ms{:else if r?.kind === "skipped"}skipped{:else if current}running…{/if}
              </span>
              {#if r?.kind === "failed"}
                <ul class="failures">
                  {#each r.failures as failure, j (j)}<li>{failure}</li>{/each}
                </ul>
              {:else if r?.kind === "skipped"}
                {#if r.why}
                  <p class="why">Skipped: {r.why}</p>
                {:else}
                  <p class="why">Needs <code>{`{{${r.needs}}}`}</code>, which a test before it did not save.</p>
                {/if}
              {/if}
            </li>
          {/each}
        </ol>
      </article>
    {:else}
      <div class="empty">
        <h2>Run your test files</h2>
        <p>Add the <code>.toml</code> test files (or REST Client <code>.http</code> files) you run with <code>hermetic test</code>, or start a new one. Each test's result shows up here as soon as it finishes, with what went wrong when one fails.</p>
        <p>Open a file with <strong>Edit</strong> to build its requests: method, URL, parameters, headers, body and checks, with environments for each base URL. Send a request to see its response, or paste a curl command to start from.</p>
      </div>
    {/if}
  </section>
</main>

<style>
  main { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(260px, 340px) 1fr; }
  main.gone, .editing.gone { display: none; }
  .editing { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .env { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-bottom: 1px solid var(--line); color: var(--muted); font-size: 13px; }
  .env select {
    flex: 1; min-height: 30px; padding: 0 8px; border-radius: 8px; border: 1px solid var(--line);
    background: var(--panel); color: var(--ink); font: inherit;
  }
  .list { display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); }
  .tools { display: flex; gap: 8px; padding: 10px; border-bottom: 1px solid var(--line); }
  .tools button { flex: 1; padding: 0 8px; white-space: nowrap; }
  ul { list-style: none; margin: 0; padding: 0; }
  .list > ul { overflow: auto; flex: 1; }
  .file {
    width: 100%; display: flex; align-items: center; justify-content: space-between; gap: 8px; text-align: left;
    padding: 12px; border: none; border-bottom: 1px solid var(--line); border-radius: 0; background: none;
  }
  .file:hover { background: var(--tint); }
  .file.selected { background: var(--tint); box-shadow: inset 3px 0 var(--accent); }
  .name { font-family: var(--mono); font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .badge { flex: none; font-size: 12px; color: var(--muted); }
  .badge.good { color: var(--good); }
  .badge.bad { color: var(--bad); }
  .none { padding: 16px 12px; color: var(--muted); }

  .detail { min-height: 0; overflow: auto; }
  article { padding: 20px 24px 32px; }
  .title { display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 18px; font-family: var(--mono); }
  .actions { display: flex; gap: 8px; }
  .meta { margin: 6px 0 0; color: var(--muted); word-break: break-all; }
  .error { margin: 16px 0 0; padding: 10px 12px; border-radius: 8px; border: 1px solid var(--line); background: var(--panel); color: var(--bad); }
  .summary { margin: 16px 0 0; }
  .summary.good strong { color: var(--good); }
  .summary.bad strong { color: var(--bad); }

  .tests { list-style: none; margin: 16px 0 0; padding: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); }
  .tests > li {
    display: grid; grid-template-columns: 20px 1fr auto; column-gap: 10px; align-items: baseline;
    padding: 10px 14px; border-bottom: 1px solid var(--line);
  }
  .tests > li:last-child { border-bottom: none; }
  .tests.gone { display: none; }
  .icon { font-weight: 700; text-align: center; }
  .passed .icon { color: var(--good); }
  .failed .icon, .failed .test-name { color: var(--bad); }
  .skipped, .pending { color: var(--muted); }
  .current .icon { color: var(--accent); }
  .ms { color: var(--muted); font-size: 12px; white-space: nowrap; }
  .failures, .why { grid-column: 2 / 4; margin: 6px 0 0; }
  .failures li {
    font-family: var(--mono); font-size: 12.5px; color: var(--bad); padding: 2px 0; word-break: break-word;
  }
  .why { font-size: 13px; }

  .empty { max-width: 60ch; padding: 48px 32px; color: var(--muted); }
  .empty h2 { color: var(--ink); font-size: 20px; margin: 0 0 8px; font-family: inherit; }
</style>
