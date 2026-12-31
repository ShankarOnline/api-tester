<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import BodyView from "./BodyView.svelte";
  import RowsTable from "./RowsTable.svelte";
  import UrlInput from "./UrlInput.svelte";
  import type { EditDoc, EditTest, EditorFile, Exchange } from "./types";

  let {
    path,
    env = $bindable(),
    onclose,
  }: {
    path: string;
    /** The environment requests are sent in; "" for none. Shared with the Tests screen. */
    env: string;
    /** Back to the list of files; `changed` if the file was saved. */
    onclose: (changed: boolean) => void;
  } = $props();

  /** A request in the editor. `_key` tells requests apart while they move around. */
  type Req = EditTest & { _key: number };
  let nextKey = 0;
  const withKey = (t: EditTest): Req => ({ ...t, _key: nextKey++ });

  let name = $state("");
  let branch = $state<string | null>(null);
  let doc = $state<{ vars: EditDoc["vars"]; envs: EditDoc["envs"]; tests: Req[] }>({ vars: [], envs: [], tests: [] });
  /** The document as last saved, to tell when there are changes. */
  let savedSnapshot = $state("");
  let problem = $state<string | null>(null);
  /** A short notice at the bottom (a toast): it never moves the layout. */
  let message = $state<{ text: string; bad: boolean; undo?: () => void } | null>(null);
  let messageTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    clearTimeout(messageTimer);
    // Errors stay until dismissed; other notices fade.
    if (message && !message.bad) {
      const shown = message;
      messageTimer = setTimeout(() => { if (message === shown) message = null; }, message.undo ? 8000 : 3000);
    }
  });
  let loadError = $state<string | null>(null);
  let savedOnce = false;

  /** Which request is open, or the file's variables and environments. */
  let selectedKey = $state<number | "vars">("vars");
  let tab = $state<"params" | "body" | "headers" | "checks" | "save">("params");
  let responseTab = $state<"response" | "headers" | "sent" | "checks">("response");
  /** The last response for each request (by key), or why there wasn't one. */
  let results = $state<Record<number, { exchange: Exchange | null; error: string | null }>>({});
  /** Values saved by responses this session, used by later requests (like a run does). */
  let session = $state<Record<string, unknown>>({});
  let sending = $state(false);
  let pasting = $state(false);
  let curlText = $state("");
  let confirmingClose = $state(false);

  const snapshot = () => JSON.stringify(doc);
  const dirty = $derived(snapshot() !== savedSnapshot);
  const selected = $derived(typeof selectedKey === "number" ? doc.tests.find((t) => t._key === selectedKey) ?? null : null);
  const selectedIndex = $derived(selected ? doc.tests.indexOf(selected) : -1);
  const result = $derived(selected ? results[selected._key] ?? null : null);
  const x = $derived(result?.exchange ?? null);

  async function load() {
    try {
      const file = await invoke<EditorFile>("open_editor", { path });
      name = file.name;
      branch = file.branch;
      doc = { vars: file.doc.vars, envs: file.doc.envs, tests: file.doc.tests.map(withKey) };
      savedSnapshot = snapshot();
      problem = file.problem;
      selectedKey = doc.tests[0]?._key ?? "vars";
      if (env && !doc.envs.some((e) => e.name === env)) env = "";
      loadError = null;
    } catch (e) {
      loadError = String(e);
    }
  }
  void load();

  /** The document as the Rust side wants it (without the editor's keys). */
  function plain(): EditDoc {
    return { vars: doc.vars, envs: doc.envs, tests: doc.tests.map(({ _key, ...t }) => t) };
  }

  async function save(): Promise<boolean> {
    try {
      problem = await invoke<string | null>("save_editor", { path, doc: plain() });
      // The file's order is now the editor's.
      doc.tests.forEach((t, i) => (t.orig = i));
      savedSnapshot = snapshot();
      savedOnce = true;
      message = { text: "Saved.", bad: false };
      return true;
    } catch (e) {
      message = { text: `Not saved: ${e}`, bad: true };
      return false;
    }
  }

  async function send() {
    if (!selected || sending) return;
    const key = selected._key;
    sending = true;
    try {
      const exchange = await invoke<Exchange>("send_request", {
        path, doc: plain(), index: selectedIndex, env: env || null, saved: session,
      });
      results[key] = { exchange, error: null };
      Object.assign(session, exchange.saved);
      responseTab = exchange.failures.length ? "checks" : "response";
    } catch (e) {
      results[key] = { exchange: null, error: String(e) };
    } finally {
      sending = false;
    }
  }

  async function copyCurl() {
    if (!selected) return;
    try {
      const command = await invoke<string>("copy_as_curl", {
        path, doc: plain(), index: selectedIndex, env: env || null, saved: session,
      });
      await navigator.clipboard.writeText(command);
      message = { text: "Copied as a curl command.", bad: false };
    } catch (e) {
      message = { text: String(e), bad: true };
    }
  }

  async function importCurl(event: SubmitEvent) {
    event.preventDefault();
    try {
      const test = await invoke<EditTest>("import_curl", { command: curlText });
      const req = withKey(test);
      doc.tests.push(req);
      selectedKey = req._key;
      tab = test.body_kind === "none" ? "params" : "body";
      pasting = false;
      curlText = "";
      message = { text: "Added from curl. Save to keep it.", bad: false };
    } catch (e) {
      message = { text: String(e), bad: true };
    }
  }

  function addRequest() {
    const req = withKey({
      orig: null, name: `request ${doc.tests.length + 1}`, method: "", url: "/", query: [], headers: [],
      body_kind: "none", body: "", status: "200", expect_headers: [], body_contains: "", expect_json: [], save: [], other: [],
    });
    doc.tests.push(req);
    selectedKey = req._key;
    tab = "params";
  }

  function duplicate(req: Req) {
    const copy = withKey({ ...JSON.parse(JSON.stringify(req)), orig: null, other: [], name: `${req.name} (copy)` });
    doc.tests.splice(doc.tests.indexOf(req) + 1, 0, copy);
    selectedKey = copy._key;
  }

  function remove(req: Req) {
    const i = doc.tests.indexOf(req);
    const [removed] = doc.tests.splice(i, 1);
    selectedKey = doc.tests[Math.min(i, doc.tests.length - 1)]?._key ?? "vars";
    message = {
      text: `Deleted ${removed.name || "the request"}.`,
      bad: false,
      undo: () => {
        doc.tests.splice(i, 0, removed);
        selectedKey = removed._key;
        message = null;
      },
    };
  }

  function move(req: Req, by: -1 | 1) {
    const i = doc.tests.indexOf(req);
    const j = i + by;
    if (j < 0 || j >= doc.tests.length) return;
    doc.tests.splice(i, 1);
    doc.tests.splice(j, 0, req);
  }

  function addEnv() {
    let n = doc.envs.length + 1;
    const taken = new Set(doc.envs.map((e) => e.name));
    let envName = doc.envs.length === 0 ? "local" : `env${n}`;
    while (taken.has(envName)) envName = `env${++n}`;
    doc.envs.push({ name: envName, vars: [{ name: "base_url", value: "", json: false }] });
  }

  function formatBody() {
    if (!selected) return;
    try {
      selected.body = JSON.stringify(JSON.parse(selected.body), null, 2);
    } catch (e) {
      message = { text: `Not valid JSON: ${(e as Error).message}`, bad: true };
    }
  }

  function close() {
    if (dirty) confirmingClose = true;
    else onclose(savedOnce);
  }

  function keys(event: KeyboardEvent) {
    const mod = event.ctrlKey || event.metaKey;
    if (mod && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void save();
    } else if (mod && event.key === "Enter") {
      event.preventDefault();
      void send();
    }
  }

  /** Every variable a request here can use: the file's, the environment's,
   *  saved by earlier requests (in the file or this session), and the catcher. */
  const known = $derived.by(() => {
    const names = new Set<string>(["catcher"]);
    doc.vars.forEach((v) => names.add(v.name));
    doc.envs.find((e) => e.name === env)?.vars.forEach((v) => names.add(v.name));
    Object.keys(session).forEach((n) => names.add(n));
    for (const t of doc.tests) {
      if (t === selected) break;
      t.save.forEach((s) => names.add(s.name));
    }
    return names;
  });

  /** Where a path like "/users" goes in the chosen environment. */
  const resolvedBase = $derived.by(() => {
    const fromEnv = doc.envs.find((e) => e.name === env)?.vars.find((v) => v.name === "base_url");
    const fromFile = doc.vars.find((v) => v.name === "base_url");
    return (fromEnv ?? fromFile)?.value ?? null;
  });

  const methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
  const methodLabel = (t: EditTest) => t.method || (t.other.includes("replay") ? "REC" : "GET");
  const mark = (key: number) => (results[key]?.exchange?.failures.length ? "bad" : "good");

  const counts = $derived(
    selected
      ? {
          params: selected.query.length,
          body: selected.body_kind === "none" ? 0 : 1,
          headers: selected.headers.length,
          checks: (selected.status ? 1 : 0) + selected.expect_headers.length + (selected.body_contains ? 1 : 0) + selected.expect_json.length,
          save: selected.save.length,
        }
      : null,
  );
  const requestTabs = [["params", "Params"], ["body", "Body"], ["headers", "Headers"], ["checks", "Checks"], ["save", "Save"]] as const;
  const sessionNames = $derived(Object.keys(session));

  function size(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(2)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
  }
  const time = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`);
  const bytes = (s: string) => new TextEncoder().encode(s).length;
</script>

<svelte:window onkeydown={keys} />

{#if message}
  <div class={["toast", { bad: message.bad }]} role={message.bad ? "alert" : "status"}>
    <span>{message.text}</span>
    {#if message.undo}<button type="button" class="undo" onclick={message.undo}>Undo</button>{/if}
    <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => (message = null)}>×</button>
  </div>
{/if}

<div class="editor">
  <header class="top">
    <button type="button" class="ghost" onclick={close} title="Back to the test files">← Files</button>
    <svg class="file-icon" viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <path d="M6 3h8l4 4v14H6z M14 3v4h4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
    </svg>
    <h2 title={path}>{name}</h2>
    {#if dirty}<span class="dirty" title="Unsaved changes">●</span>{/if}
    <span class="spacer"></span>
    {#if branch}
      <span class="chip" title="Git branch of the repository this file is in">
        <svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true">
          <g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">
            <circle cx="6" cy="5" r="2" /><circle cx="6" cy="19" r="2" /><circle cx="18" cy="8" r="2" />
            <path d="M6 7v10M18 10c0 4-6 3-11.5 7" />
          </g>
        </svg>
        {branch}
      </span>
    {/if}
    <label class="chip env" title="Environment: its variables replace the file's">
      <svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true">
        <g fill="none" stroke="currentColor" stroke-width="1.8"><ellipse cx="12" cy="6" rx="7" ry="3" /><path d="M5 6v12c0 1.7 3.1 3 7 3s7-1.3 7-3V6M5 12c0 1.7 3.1 3 7 3s7-1.3 7-3" /></g>
      </svg>
      <span class="visually-hidden">Environment</span>
      <select bind:value={env}>
        <option value="">No environment</option>
        {#each doc.envs as e (e.name)}<option value={e.name}>{e.name}</option>{/each}
      </select>
    </label>
    <button type="button" class="primary" onclick={save} disabled={!dirty} title="Save (Ctrl+S)">Save</button>
  </header>

  {#if confirmingClose}
    <p class="banner" role="alert">
      <span>There are unsaved changes in {name}.</span>
      <span class="banner-actions">
        <button type="button" class="primary" onclick={async () => { if (await save()) onclose(true); }}>Save and close</button>
        <button type="button" onclick={() => onclose(savedOnce)}>Discard changes</button>
        <button type="button" onclick={() => (confirmingClose = false)}>Keep editing</button>
      </span>
    </p>
  {/if}
  {#if loadError}<p class="banner bad" role="alert">{loadError}</p>{/if}
  {#if problem}<p class="banner warn" role="status"><strong>Won't run yet:</strong> {problem}</p>{/if}

  <div class="body">
    <nav aria-label="Requests">
      <div class="nav-head">
        <span>Requests</span>
        <span class="nav-actions">
          <button type="button" class="icon" onclick={() => (pasting = !pasting)} aria-expanded={pasting} title="Paste a curl command">curl</button>
          <button type="button" class="icon" onclick={addRequest} title="New request" aria-label="New request">+</button>
        </span>
      </div>
      {#if pasting}
        <form class="paste" onsubmit={importCurl}>
          <label for="curl">Paste a curl command (from dev tools, API docs…)</label>
          <textarea id="curl" bind:value={curlText} rows="6" spellcheck="false" placeholder={"curl 'https://api.example.com/users' \\\n  -H 'accept: application/json'"}></textarea>
          <button type="submit" class="primary" disabled={!curlText.trim()}>Add request</button>
        </form>
      {/if}
      <button type="button" class={["item", { current: selectedKey === "vars" }]} onclick={() => (selectedKey = "vars")}>
        <span class="method vars">{"{ }"}</span><span class="req-name">Variables &amp; environments</span>
      </button>
      <ul>
        {#each doc.tests as t (t._key)}
          <li>
            <button type="button" class={["item", { current: selectedKey === t._key }]} onclick={() => (selectedKey = t._key)}>
              <span class={["method", methodLabel(t).toLowerCase()]}>{methodLabel(t)}</span>
              <span class="req-name">{t.name || "(no name)"}</span>
              {#if results[t._key]?.exchange}
                <span class={["mark", mark(t._key)]} aria-label={mark(t._key) === "bad" ? "failed" : "passed"}>{mark(t._key) === "bad" ? "✗" : "✓"}</span>
              {:else if results[t._key]?.error}
                <span class="mark bad" aria-label="error">!</span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
    </nav>

    {#if selectedKey === "vars"}
      <section class="vars-pane">
        <div class="section">
          <h3>Variables</h3>
          <p class="hint">Used as <code>{"{{name}}"}</code> in any request. A URL that starts with <code>/</code> is added to <code>base_url</code>.</p>
          <RowsTable bind:rows={doc.vars} label="Variables" typed namePlaceholder="base_url" valuePlaceholder="https://api.example.com" />
        </div>
        <div class="section">
          <h3>Environments</h3>
          <p class="hint">Each environment replaces variables with its own values, like a different <code>base_url</code> for local, staging and production. Pick one at the top right, or run with <code>hermetic test --env NAME</code>.</p>
          {#each doc.envs as e, i (i)}
            <div class="env-card">
              <div class="env-head">
                <label>Name <input bind:value={e.name} spellcheck="false" aria-label={`Environment ${i + 1} name`} /></label>
                <button type="button" onclick={() => { if (env === e.name) env = ""; doc.envs.splice(i, 1); }}>Remove</button>
              </div>
              <RowsTable bind:rows={e.vars} label={`Variables of ${e.name}`} typed namePlaceholder="base_url" valuePlaceholder="http://localhost:3000" />
            </div>
          {/each}
          <button type="button" onclick={addEnv}>+ Environment</button>
        </div>
        <div class="section">
          <h3>From responses</h3>
          {#if sessionNames.length === 0}
            <p class="hint">Values a request saves (its <em>Save</em> tab) appear here after you send it, and later requests can use them, as in a run.</p>
          {:else}
            <table class="kv"><tbody>
              {#each sessionNames as n (n)}<tr><th scope="row">{n}</th><td>{JSON.stringify(session[n])}</td></tr>{/each}
            </tbody></table>
            <button type="button" onclick={() => (session = {})}>Forget them</button>
          {/if}
        </div>
      </section>
    {:else if selected}
      <section class="work">
        <div class="title-row">
          <input class="name" bind:value={selected.name} aria-label="Request name" placeholder="Request name" />
          <span class="row-actions">
            <button type="button" class="icon" onclick={() => move(selected, -1)} disabled={selectedIndex === 0} aria-label="Move up" title="Move up">↑</button>
            <button type="button" class="icon" onclick={() => move(selected, 1)} disabled={selectedIndex === doc.tests.length - 1} aria-label="Move down" title="Move down">↓</button>
            <button type="button" class="icon" onclick={() => duplicate(selected)} title="Duplicate">Duplicate</button>
            <button type="button" class="icon" onclick={() => remove(selected)} title="Delete this request">Delete</button>
          </span>
        </div>

        <form class="urlbar" onsubmit={(e) => { e.preventDefault(); void send(); }}>
          <select class={["verb", methodLabel(selected).toLowerCase()]} bind:value={selected.method} aria-label="Method">
            <option value="">{selected.other.includes("replay") ? "REC" : "GET"}</option>
            {#each methods.filter((m) => m !== "GET" || selected.method === "GET") as m (m)}<option value={m}>{m}</option>{/each}
          </select>
          <UrlInput bind:value={selected.url} {known} placeholder={"/users/{{user_id}}  or  https://…"} />
          <button type="button" class="icon code" onclick={copyCurl} title="Copy as a curl command (variables filled in)" aria-label="Copy as curl">&lt;/&gt;</button>
          <button type="submit" class="primary send" disabled={sending} title="Send (Ctrl+Enter)">{sending ? "Sending…" : "Send"}</button>
        </form>
        {#if selected.url.startsWith("/")}
          <p class="resolved">
            {#if resolvedBase}<code>{resolvedBase.replace(/\/$/, "")}{selected.url}</code>{:else}Starts with <code>/</code>: set <code>base_url</code> in Variables or the environment.{/if}
          </p>
        {/if}

        <div class="split">
          <div class="pane">
            <div class="tabs" role="tablist" aria-label="Request">
              {#each requestTabs as [id, label] (id)}
                <button type="button" role="tab" aria-selected={tab === id} onclick={() => (tab = id)}>
                  {label}{#if counts && counts[id] > 0}<sup>{counts[id]}</sup>{/if}
                </button>
              {/each}
            </div>
            <div class="pane-body" role="tabpanel">
              {#if tab === "params"}
                <h4>Query</h4>
                <RowsTable bind:rows={selected.query} label="Query parameters" namePlaceholder="Name" valuePlaceholder="Value" />
                <p class="hint">Added to the URL, encoded, when it is sent. <code>{"{{variables}}"}</code> work in values.</p>
              {:else if tab === "body"}
                <div class="body-kind" role="radiogroup" aria-label="Body">
                  {#each [["none", "None"], ["json", "JSON"], ["text", "Text"]] as [id, label] (id)}
                    <label><input type="radio" bind:group={selected.body_kind} value={id} /> {label}</label>
                  {/each}
                  {#if selected.body_kind === "json"}<button type="button" class="icon" onclick={formatBody}>Format</button>{/if}
                </div>
                {#if selected.body_kind !== "none"}
                  <textarea bind:value={selected.body} rows="14" spellcheck="false" aria-label="Body"
                    placeholder={selected.body_kind === "json" ? '{ "name": "{{name}}" }' : "Raw text, sent as it is"}></textarea>
                  <p class="hint">{selected.body_kind === "json" ? "Sent with Content-Type: application/json. A value that is exactly \"{{name}}\" keeps the variable's type." : "Sent exactly as written; add a Content-Type header if your API needs one."}</p>
                {:else}
                  <p class="hint">No body. Choose JSON or Text to send one.</p>
                {/if}
              {:else if tab === "headers"}
                <RowsTable bind:rows={selected.headers} label="Headers" namePlaceholder="Name" valuePlaceholder="Value" />
              {:else if tab === "checks"}
                <div class="checks">
                  <label>Status <input bind:value={selected.status} inputmode="numeric" placeholder="200" size="5" /></label>
                  <label class="grow">Body contains <input bind:value={selected.body_contains} placeholder="text the body must include" /></label>
                </div>
                <h4>JSON values</h4>
                <RowsTable bind:rows={selected.expect_json} label="JSON checks" nameLabel="JSON Pointer" valueLabel="Expected" typed newIsJson
                  namePlaceholder="/user/id" valuePlaceholder={'7  or  "Ada"  or  true'} />
                <h4>Headers</h4>
                <RowsTable bind:rows={selected.expect_headers} label="Header checks" nameLabel="Header" valueLabel="Exact value"
                  namePlaceholder="content-type" valuePlaceholder="application/json" />
              {:else if tab === "save"}
                <RowsTable bind:rows={selected.save} label="Saved values" nameLabel="Variable" valueLabel="JSON Pointer"
                  namePlaceholder="user_id" valuePlaceholder="/id" />
                <p class="hint">Picks values out of the JSON response for later requests, as <code>{"{{user_id}}"}</code>. Saved only when the checks pass.</p>
              {/if}
              {#if selected.other.length > 0}
                <p class="hint">Also in this test, kept as it is: <code>{selected.other.join(", ")}</code>. Edit those in the file.</p>
              {/if}
            </div>
          </div>

          <div class="pane response" aria-live="polite">
            <div class="tabs" role="tablist" aria-label="Response">
              <button type="button" role="tab" aria-selected={responseTab === "response"} onclick={() => (responseTab = "response")}>Response</button>
              <button type="button" role="tab" aria-selected={responseTab === "headers"} onclick={() => (responseTab = "headers")}>
                Headers{#if x}<sup>{x.headers.length}</sup>{/if}
              </button>
              <button type="button" role="tab" aria-selected={responseTab === "sent"} onclick={() => (responseTab = "sent")}>Sent</button>
              <button type="button" role="tab" aria-selected={responseTab === "checks"} onclick={() => (responseTab = "checks")}>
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
              {:else if responseTab === "response"}
                <BodyView text={x.body} />
              {:else if responseTab === "headers"}
                <table class="kv"><tbody>{#each x.headers as [k, v], i (i)}<tr><th scope="row">{k}</th><td>{v}</td></tr>{/each}</tbody></table>
              {:else if responseTab === "sent"}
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
                {#each x.notes as n, i (i)}<p class="hint">{n}</p>{/each}
              {/if}
            </div>
          </div>
        </div>
      </section>
    {/if}
  </div>
</div>

<style>
  .editor { flex: 1; min-height: 0; display: flex; flex-direction: column; }
  .top { display: flex; align-items: center; gap: 10px; padding: 8px 14px; border-bottom: 1px solid var(--line); background: var(--panel); }
  .file-icon { color: var(--muted); flex: none; }
  h2 { margin: 0; font-size: 15px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .dirty { color: var(--accent); font-size: 12px; }
  .spacer { flex: 1; }
  .chip {
    display: inline-flex; align-items: center; gap: 6px; min-height: 32px; padding: 0 10px;
    border: 1px solid var(--line); border-radius: 8px; color: var(--ink); font-size: 13px; background: var(--panel);
  }
  .chip svg { color: var(--muted); }
  .env select { border: none; background: none; color: inherit; font: inherit; padding: 0 2px; min-height: 28px; }
  .ghost { border-color: transparent; background: none; color: var(--muted); }
  .banner {
    margin: 0; padding: 6px 14px; display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap;
    background: var(--tint); border-bottom: 1px solid var(--line);
  }
  .banner.bad { color: var(--bad); }
  .banner.warn { background: var(--panel); }
  .banner-actions { display: flex; gap: 8px; }
  .dismiss { min-height: 26px; padding: 0 6px; border: none; background: none; color: inherit; font-size: 18px; }
  .toast {
    position: fixed; z-index: 10; bottom: 18px; left: 50%; transform: translateX(-50%);
    display: flex; align-items: center; gap: 10px; max-width: min(720px, 90vw); padding: 8px 8px 8px 16px;
    border-radius: 10px; background: var(--ink); color: var(--bg); box-shadow: 0 8px 24px rgb(0 0 0 / .25);
  }
  .toast.bad { background: var(--bad); color: #fff; }
  .undo { min-height: 28px; border: none; background: none; color: inherit; font-weight: 700; text-decoration: underline; }

  .body { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(220px, 270px) 1fr; }
  nav { display: flex; flex-direction: column; min-height: 0; overflow: auto; border-right: 1px solid var(--line); background: var(--panel); }
  .nav-head {
    display: flex; align-items: center; justify-content: space-between; padding: 8px 10px 8px 14px;
    font-weight: 600; font-size: 13px; color: var(--muted);
  }
  .nav-actions { display: flex; gap: 4px; }
  nav ul { list-style: none; margin: 0; padding: 0; }
  .item {
    width: 100%; display: flex; align-items: center; gap: 10px; text-align: left; min-height: 34px;
    padding: 0 12px 0 14px; border: none; border-radius: 0; background: none;
  }
  .item:hover { background: var(--tint); }
  .item.current { background: var(--tint); box-shadow: inset 3px 0 var(--accent); }
  .method { flex: none; width: 46px; font: 700 11px var(--mono); color: var(--muted); }
  .method.get, .verb.get { color: #067647; }
  .method.post, .verb.post { color: #b54708; }
  .method.put, .method.patch, .verb.put, .verb.patch { color: #175cd3; }
  .method.delete, .verb.delete { color: var(--bad); }
  @media (prefers-color-scheme: dark) {
    .method.get, .verb.get { color: #75e0a7; }
    .method.post, .verb.post { color: #fec84b; }
    .method.put, .method.patch, .verb.put, .verb.patch { color: #84caff; }
  }
  .req-name { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .mark { flex: none; font-weight: 700; }
  .mark.good, .good { color: var(--good); }
  .mark.bad, .bad { color: var(--bad); }
  .paste { display: flex; flex-direction: column; gap: 8px; padding: 0 10px 12px; font-size: 13px; color: var(--muted); }
  .paste textarea { padding: 8px; font: 12px var(--mono); resize: vertical; }
  .icon { min-height: 28px; padding: 0 8px; font-size: 13px; }

  .vars-pane { min-height: 0; overflow: auto; padding: 18px 22px 28px; }
  .section { margin-bottom: 24px; max-width: 900px; }
  h3 { margin: 0 0 4px; font-size: 13px; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); }
  h4 { margin: 4px 0 8px; font-size: 13px; font-weight: 600; color: var(--muted); }
  .hint { margin: 8px 0; color: var(--muted); font-size: 13px; }
  .env-card { padding: 10px 12px; margin-bottom: 10px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); }
  .env-head { display: flex; justify-content: space-between; align-items: center; gap: 8px; margin-bottom: 6px; color: var(--muted); }
  .env-head input { font-family: var(--mono); margin-left: 6px; }

  .work { min-height: 0; display: flex; flex-direction: column; padding: 12px 16px 0; }
  .title-row { display: flex; align-items: center; gap: 8px; }
  .name { flex: 1; min-width: 0; border-color: transparent; background: none; font-size: 15px; font-weight: 600; padding: 0 6px; }
  .name:hover, .name:focus { border-color: var(--line); }
  .row-actions { display: flex; gap: 4px; }
  .urlbar {
    display: flex; align-items: center; gap: 0; margin-top: 8px; padding: 2px 2px 2px 4px;
    border: 1px solid var(--line); border-radius: 10px; background: var(--panel);
  }
  .urlbar:focus-within { border-color: var(--accent); }
  .verb { border: none; background: none; font: 700 13px var(--mono); padding: 0 6px; min-height: 38px; color: inherit; }
  .code { border: none; background: none; color: var(--muted); font-family: var(--mono); }
  .send { min-height: 38px; padding: 0 22px; margin-left: 4px; }
  .resolved { margin: 6px 4px 0; color: var(--muted); font-size: 12.5px; word-break: break-all; }

  .split { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); margin-top: 10px; }
  .pane { min-height: 0; display: flex; flex-direction: column; }
  .pane + .pane { border-left: 1px solid var(--line); padding-left: 16px; }
  .pane:first-child { padding-right: 16px; }
  .tabs { display: flex; align-items: center; gap: 0; border-bottom: 1px solid var(--line); flex-wrap: nowrap; min-width: 0; }
  [role="tab"] {
    min-height: 36px; padding: 0 9px; border: none; border-radius: 0; background: none; color: var(--muted);
    box-shadow: inset 0 -2px transparent; white-space: nowrap; flex: none;
  }
  [role="tab"][aria-selected="true"] { color: var(--ink); font-weight: 600; box-shadow: inset 0 -2px var(--accent); }
  sup { margin-left: 3px; font-size: 10px; color: var(--accent); }
  .stats { display: flex; flex: none; gap: 10px; align-items: baseline; font-size: 13px; color: var(--muted); padding-right: 4px; white-space: nowrap; }
  .stats strong { font-weight: 700; }
  .pane-body { flex: 1; min-height: 0; overflow: auto; padding: 12px 2px 20px; }
  .body-kind { display: flex; align-items: center; gap: 16px; margin-bottom: 10px; }
  .body-kind label { display: flex; align-items: center; gap: 6px; }
  textarea {
    width: 100%; padding: 10px; border-radius: 8px; border: 1px solid var(--line); background: var(--panel);
    color: inherit; font: 13px/1.55 var(--mono); resize: vertical;
  }
  select { color: inherit; }
  .checks { display: flex; gap: 14px; flex-wrap: wrap; margin-bottom: 14px; }
  .checks label { display: flex; align-items: center; gap: 8px; color: var(--muted); }
  .checks .grow { flex: 1; }
  .checks .grow input { flex: 1; min-width: 0; }
  .waiting { padding: 30px 8px; color: var(--muted); text-align: center; }
  kbd { font: 11px var(--mono); padding: 1px 5px; border: 1px solid var(--line); border-radius: 4px; }
  .error { margin: 0; color: var(--bad); }
  .good-line { margin: 0 0 10px; color: var(--good); font-weight: 600; }
  .failures { list-style: none; margin: 0 0 10px; padding: 0; font: 13px var(--mono); color: var(--bad); }
  .failures li { padding: 3px 0; }
  .sent { margin: 0; font: 13px/1.6 var(--mono); white-space: pre-wrap; word-break: break-word; }
  .kv { width: 100%; border-collapse: collapse; font: 13px var(--mono); }
  .kv th, .kv td { text-align: left; vertical-align: top; padding: 5px 8px; border-bottom: 1px solid var(--line); }
  .kv th { white-space: nowrap; width: 1%; color: var(--muted); font-weight: 600; }
  .kv td { word-break: break-all; }
  .visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
