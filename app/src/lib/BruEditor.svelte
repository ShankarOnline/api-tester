<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { saveChecked } from "./secrets.svelte";
  import KvTable from "./KvTable.svelte";
  import ResponsePane from "./ResponsePane.svelte";
  import UrlInput from "./UrlInput.svelte";
  import AuthExtra from "./AuthExtra.svelte";
  import type { BruOpened, BruRequest, Exchange, Kv } from "./types";

  // One request of a Bruno collection, with Bruno's tabs. It edits the
  // .bru file: saving changes only what changed.
  let {
    path,
    env,
    known,
    active = true,
    session = $bindable(),
    dirty = $bindable(false),
    onsaved,
    onmessage,
    developer = false,
  }: {
    path: string;
    /** False while its screen is hidden: keys are for the screen that shows. */
    active?: boolean;
    /** The environment requests are sent in; "" for none. */
    env: string;
    /** Variables the collection and environment set, for colouring URLs. */
    known: Set<string>;
    /** Values saved by responses this session, shared by the collection's requests. */
    session: Record<string, unknown>;
    dirty?: boolean;
    /** After a save (the name may have changed). */
    onsaved: () => void;
    onmessage: (text: string, bad?: boolean) => void;
    /** Developer Mode: scripts may run external commands. */
    developer?: boolean;
  } = $props();

  let req = $state<BruRequest | null>(null);
  let notes = $state<string[]>([]);
  /** Names the request's own file sets (a .http file's variables). */
  let fileKnown = $state<string[]>([]);
  let loadError = $state<string | null>(null);
  let savedSnapshot = $state("");
  let tab = $state<"params" | "body" | "headers" | "auth" | "vars" | "assert" | "script" | "tests" | "docs">("params");
  let responseTab = $state<"response" | "headers" | "sent" | "checks">("response");
  let result = $state<{ exchange: Exchange | null; error: string | null } | null>(null);
  let sending = $state(false);

  $effect(() => {
    dirty = req !== null && JSON.stringify(req) !== savedSnapshot;
  });

  async function load() {
    try {
      const opened = await invoke<BruOpened>("open_bru", { path });
      req = opened.request;
      notes = opened.notes;
      fileKnown = opened.known;
      savedSnapshot = JSON.stringify(req);
      lastUrl = req.url;
      lastParams = JSON.stringify(req.params);
      loadError = null;
    } catch (e) {
      loadError = String(e);
    }
  }
  void load();

  export async function save(): Promise<boolean> {
    if (!req) return false;
    try {
      await saveChecked("save_bru", { path, request: req });
      savedSnapshot = JSON.stringify(req);
      onmessage("Saved.");
      onsaved();
      return true;
    } catch (e) {
      onmessage(`Not saved: ${e}`, true);
      return false;
    }
  }

  async function send() {
    if (!req || sending) return;
    sending = true;
    try {
      const exchange = await invoke<Exchange>("send_bru", { path, request: req, env: env || null, saved: session, developer });
      result = { exchange, error: null };
      Object.assign(session, exchange.saved);
      responseTab = exchange.failures.length ? "checks" : "response";
    } catch (e) {
      result = { exchange: null, error: String(e) };
    } finally {
      sending = false;
    }
  }

  async function copyCurl() {
    if (!req) return;
    try {
      const command = await invoke<string>("curl_bru", { path, request: req, env: env || null, saved: session });
      await navigator.clipboard.writeText(command);
      onmessage("Copied as a curl command.");
    } catch (e) {
      onmessage(String(e), true);
    }
  }

  function keys(event: KeyboardEvent) {
    if (!active) return;
    const mod = event.ctrlKey || event.metaKey;
    if (mod && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void save();
    } else if (mod && event.key === "Enter") {
      event.preventDefault();
      void send();
    }
  }

  // The URL's query and the Params table stay in step, as in Bruno: edit
  // either one and the other follows. Switched-off params aren't in the URL.
  let lastUrl = "";
  let lastParams = "";
  const splitQuery = (url: string) => {
    const at = url.indexOf("?");
    return at < 0 ? [url, ""] : [url.slice(0, at), url.slice(at + 1)];
  };
  $effect(() => {
    if (!req || req.url === lastUrl) return;
    lastUrl = req.url;
    const [base, query] = splitQuery(req.url);
    const fromUrl: Kv[] = query
      ? query.split("&").map((part) => {
          const eq = part.indexOf("=");
          return eq < 0
            ? { name: part, value: "", enabled: true }
            : { name: part.slice(0, eq), value: part.slice(eq + 1), enabled: true };
        })
      : [];
    // A parameter keeps its description (matched by name, in order).
    const before = req.params.filter((p) => p.enabled);
    for (const p of fromUrl) {
      const i = before.findIndex((b) => b.name === p.name);
      if (i >= 0) {
        if (before[i].description) p.description = before[i].description;
        before.splice(i, 1);
      }
    }
    req.params = [...fromUrl, ...req.params.filter((p) => !p.enabled)];
    lastParams = JSON.stringify(req.params);
    // Path parameters: one row per `:name` in the path, keeping values.
    const names = [...base.matchAll(/\/:([A-Za-z0-9_-]+)/g)].map((m) => m[1]);
    req.path_params = names.map((n) => req!.path_params.find((p) => p.name === n) ?? { name: n, value: "", enabled: true });
  });
  $effect(() => {
    if (!req) return;
    const now = JSON.stringify(req.params);
    if (now === lastParams) return;
    lastParams = now;
    const [base] = splitQuery(req.url);
    const query = req.params.filter((p) => p.enabled && p.name).map((p) => (p.value === "" ? p.name : `${p.name}=${p.value}`)).join("&");
    req.url = query ? `${base}?${query}` : base;
    lastUrl = req.url;
  });

  // Auth fields live in rows named after them.
  function authField(name: string): string {
    return req?.auth.find((r) => r.name === name)?.value ?? "";
  }
  function setAuthField(name: string, value: string) {
    if (!req) return;
    const row = req.auth.find((r) => r.name === name);
    if (row) row.value = value;
    else req.auth.push({ name, value, enabled: true });
  }
  const AUTH_FIELDS: Record<string, string[]> = {
    basic: ["username", "password"],
    bearer: ["token"],
    apikey: ["key", "value", "placement"],
    digest: ["username", "password"],
    oauth2: ["grant_type", "access_token_url", "client_id", "client_secret", "scope", "credentials_placement", "token_placement", "token_header_prefix", "authorization_url", "callback_url", "state", "pkce"],
    awsv4: ["accessKeyId", "secretAccessKey", "sessionToken", "service", "region"],
  };
  const DEFAULTS: Record<string, string> = {
    placement: "header", grant_type: "client_credentials", credentials_placement: "body", token_placement: "header", token_header_prefix: "Bearer", callback_url: "http://127.0.0.1:7777/callback", pkce: "true",
  };
  // Switching mode starts from that mode's fields (the old mode's block
  // stays in the file, as Bruno keeps it).
  let lastAuthMode = "";
  $effect(() => {
    if (!req) return;
    if (lastAuthMode && req.auth_mode !== lastAuthMode) {
      req.auth = (AUTH_FIELDS[req.auth_mode] ?? []).map((name) => ({
        name, value: DEFAULTS[name] ?? "", enabled: true,
      }));
    }
    lastAuthMode = req.auth_mode;
  });

  const methods = ["get", "post", "put", "patch", "delete", "head", "options"];
  const bodyModes: [string, string][] = [
    ["none", "None"], ["json", "JSON"], ["text", "Text"], ["xml", "XML"], ["sparql", "SPARQL"],
    ["formUrlEncoded", "Form URL-encoded"], ["graphql", "GraphQL"],
  ];
  const authModes: [string, string][] = [
    ["inherit", "Inherit from folder"], ["none", "No auth"], ["basic", "Basic"], ["bearer", "Bearer token"], ["apikey", "API key"],
    ["digest", "Digest"], ["oauth2", "OAuth 2"], ["awsv4", "AWS Signature v4"],
  ];

  const counts = $derived(
    req
      ? {
          params: req.params.filter((p) => p.enabled).length + req.path_params.length,
          body: req.body_mode === "none" ? 0 : 1,
          headers: req.headers.filter((h) => h.enabled).length,
          auth: req.auth_mode === "none" || req.auth_mode === "inherit" ? 0 : 1,
          vars: req.vars_pre.length + req.vars_post.length,
          assert: req.asserts.filter((a) => a.enabled).length,
          script: (req.script_pre.trim() ? 1 : 0) + (req.script_post.trim() ? 1 : 0),
          tests: req.tests.trim() ? 1 : 0,
          docs: req.docs.trim() ? 1 : 0,
        }
      : null,
  );
  /** One request of a .http file, which has no request variables or tests. */
  const isHttp = $derived(/\.(http|rest)#\d+$/i.test(path));
  /** One test of a .toml file: no request variables, scripts or docs. */
  const isToml = $derived(/\.toml#\d+$/i.test(path));
  const allTabs = [
    ["params", "Params"], ["body", "Body"], ["headers", "Headers"], ["auth", "Auth"], ["vars", "Vars"],
    ["assert", "Assert"], ["script", "Script"], ["tests", "Tests"], ["docs", "Docs"],
  ] as const;
  const tabs = $derived(
    isHttp ? allTabs.filter(([id]) => id !== "vars" && id !== "tests")
    : isToml ? allTabs.filter(([id]) => !["tests", "docs"].includes(id))
    : allTabs,
  );

  /** Variables this request can use: the collection's, the environment's, its own, saved ones. */
  const allKnown = $derived.by(() => {
    const names = new Set(known);
    fileKnown.forEach((n) => names.add(n));
    req?.vars_pre.forEach((v) => names.add(v.name));
    Object.keys(session).forEach((n) => names.add(n));
    return names;
  });
</script>

<svelte:window onkeydown={keys} />

{#if loadError}
  <p class="error-banner" role="alert">{loadError}</p>
{:else if req}
  <section class="work">
    <div class="title-row">
      <input class="name" bind:value={req.name} aria-label="Request name" placeholder="Request name" />
      {#if dirty}<span class="dirty" title="Unsaved changes">●</span>{/if}
      <button type="button" class="primary" onclick={save} disabled={!dirty} title="Save (Ctrl+S)">Save</button>
    </div>
    {#if notes.length}
      <ul class="notes" aria-label="Not run yet">{#each notes as n, i (i)}<li>{n}</li>{/each}</ul>
    {/if}

    <form class="urlbar" onsubmit={(e) => { e.preventDefault(); void send(); }}>
      <select class={["verb", req.method]} bind:value={req.method} aria-label="Method">
        {#each methods as m (m)}<option value={m}>{m.toUpperCase()}</option>{/each}
        {#if !methods.includes(req.method)}<option value={req.method}>{req.method.toUpperCase()}</option>{/if}
      </select>
      <UrlInput bind:value={req.url} known={allKnown} placeholder={"{{host}}/users/:id"} />
      <button type="button" class="icon code" onclick={copyCurl} title="Copy as a curl command (variables filled in)" aria-label="Copy as curl">&lt;/&gt;</button>
      <button type="submit" class="primary send" disabled={sending} title="Send (Ctrl+Enter)">{sending ? "Sending…" : "Send"}</button>
    </form>

    <div class="split">
      <div class="pane">
        <div class="tabs" role="tablist" aria-label="Request">
          {#each tabs as [id, label] (id)}
            <button type="button" role="tab" aria-selected={tab === id} onclick={() => (tab = id)}>
              {label}{#if counts && counts[id] > 0}<sup>{counts[id]}</sup>{/if}
            </button>
          {/each}
        </div>
        <div class="pane-body" role="tabpanel">
          {#if tab === "params"}
            <h4>Query</h4>
            <KvTable bind:rows={req.params} label="Query parameters" valuePlaceholder="value" descriptions={!isHttp && !isToml} />
            <p class="hint">Kept in step with the URL. A switched-off parameter stays here but isn't sent.</p>
            {#if req.path_params.length}
              <h4>Path</h4>
              <table class="path">
                <tbody>
                  {#each req.path_params as p, i (p.name)}
                    <tr>
                      <th scope="row"><code>:{p.name}</code></th>
                      <td><input bind:value={req.path_params[i].value} aria-label={`Path parameter ${p.name}`} spellcheck="false" placeholder={"{{" + p.name + "}}"} /></td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            {:else}
              <p class="hint">Put <code>:name</code> in the path (like <code>/users/:id</code>) for a path parameter.</p>
            {/if}
          {:else if tab === "body" && req.body_mode === "ws"}
            <p class="hint">A WebSocket request. Hermetic connects, sends the messages in the file in order, and waits for an answer to each. The answers are checked as a JSON list: <code>res.body[0]</code> is the first.</p>
            <p class="hint">The messages are kept as they are here: change them in the file, or in Bruno.</p>
          {:else if tab === "body" && req.body_mode === "grpc"}
            <p class="hint">A gRPC request. Hermetic calls the method with the messages in the file and checks the answer as JSON: <code>res.body.field</code>, or <code>res.body[0]</code> for the first message when the server sends a stream. A call that ends with a status other than OK fails.</p>
            <p class="hint">The method, the <code>.proto</code> file, the metadata and the messages are kept as they are here: change them in the file, or in Bruno.</p>
          {:else if tab === "body"}
            <label class="mode">Body
              <select bind:value={req.body_mode}>
                {#each bodyModes as [id, label] (id)}<option value={id}>{label}</option>{/each}
                {#if !bodyModes.some(([id]) => id === req!.body_mode)}<option value={req.body_mode}>{req.body_mode} (not sent yet)</option>{/if}
              </select>
            </label>
            {#if ["json", "text", "xml", "sparql", "graphql"].includes(req.body_mode)}
              <textarea bind:value={req.body} rows="12" spellcheck="false" aria-label={req.body_mode === "graphql" ? "GraphQL query" : "Body"}
                placeholder={req.body_mode === "json" ? '{ "name": "{{name}}" }' : ""}></textarea>
              {#if req.body_mode === "graphql"}
                <h4>Variables</h4>
                <textarea bind:value={req.graphql_vars} rows="5" spellcheck="false" aria-label="GraphQL variables" placeholder={'{ "id": "{{id}}" }'}></textarea>
                <p class="hint">A response with <code>errors</code> fails, unless a check looks at <code>errors</code>. With a <code>ws://</code> URL this is a subscription, and the results come back as a JSON list.</p>
              {/if}
            {:else if req.body_mode === "formUrlEncoded"}
              <KvTable bind:rows={req.form} label="Form fields" />
            {:else if req.body_mode !== "none"}
              <p class="hint">Hermetic doesn't send {req.body_mode} bodies yet. It's kept in the file as it is.</p>
            {/if}
          {:else if tab === "headers"}
            <KvTable bind:rows={req.headers} label="Headers" valuePlaceholder="value" descriptions={!isHttp && !isToml} />
            {#if isHttp}<p class="hint">A header switched off stays in the file, commented out.</p>{:else}<p class="hint">Added to the collection's and folders' headers; one of the same name here wins.</p>{/if}
          {:else if tab === "auth"}
            <label class="mode">Auth
              <select bind:value={req.auth_mode}>
                {#each authModes as [id, label] (id)}<option value={id}>{label}</option>{/each}
                {#if !authModes.some(([id]) => id === req!.auth_mode)}<option value={req.auth_mode}>{req.auth_mode} (not sent yet)</option>{/if}
              </select>
            </label>
            {#if req.auth_mode === "basic"}
              <div class="fields">
                <label>Username <input value={authField("username")} oninput={(e) => setAuthField("username", e.currentTarget.value)} spellcheck="false" /></label>
                <label>Password <input value={authField("password")} oninput={(e) => setAuthField("password", e.currentTarget.value)} spellcheck="false" placeholder={"{{password}}"} /></label>
              </div>
            {:else if req.auth_mode === "bearer"}
              <div class="fields">
                <label>Token <input value={authField("token")} oninput={(e) => setAuthField("token", e.currentTarget.value)} spellcheck="false" placeholder={"{{token}}"} /></label>
              </div>
            {:else if req.auth_mode === "apikey"}
              <div class="fields">
                <label>Key <input value={authField("key")} oninput={(e) => setAuthField("key", e.currentTarget.value)} spellcheck="false" placeholder="x-api-key" /></label>
                <label>Value <input value={authField("value")} oninput={(e) => setAuthField("value", e.currentTarget.value)} spellcheck="false" placeholder={"{{api_key}}"} /></label>
                <label>Add to
                  <select value={authField("placement") || "header"} onchange={(e) => setAuthField("placement", e.currentTarget.value)}>
                    <option value="header">Header</option><option value="queryparams">Query</option>
                  </select>
                </label>
              </div>
            {:else if ["digest", "oauth2", "awsv4"].includes(req.auth_mode)}
              <AuthExtra mode={req.auth_mode} bind:rows={req.auth} />
            {:else if req.auth_mode === "inherit"}
              <p class="hint">Uses the auth of the folder (or the collection) this request is in.</p>
            {:else if req.auth_mode !== "none"}
              <p class="hint">Hermetic doesn't send {req.auth_mode} auth yet. It's kept in the file as it is.</p>
            {/if}
            <p class="hint">Keep secrets out of git: use <code>{"{{process.env.NAME}}"}</code> with a <code>.env</code> file that git ignores.</p>
          {:else if tab === "vars"}
            <h4>Before the request</h4>
            <KvTable bind:rows={req.vars_pre} label="Variables set before the request" valuePlaceholder="value" descriptions={!isHttp && !isToml} />
            <h4>From the response</h4>
            <KvTable bind:rows={req.vars_post} label="Variables set from the response" valueLabel="Expression" valuePlaceholder="res.body.token" />
            <p class="hint">Saved for the requests after this one, like <code>token</code> = <code>res.body.token</code>.</p>
          {:else if tab === "assert"}
            <KvTable bind:rows={req.asserts} label="Assertions" nameLabel="Expression" valueLabel="Operator and value"
              namePlaceholder="res.status" valuePlaceholder="eq 200" />
            <p class="hint">
              Operators: eq, neq, gt, gte, lt, lte, in, notIn, contains, notContains, length, matches, notMatches,
              startsWith, endsWith, between, isEmpty, isNotEmpty, isNull, isUndefined, isDefined, isTruthy, isFalsy,
              isJson, isNumber, isString, isBoolean, isArray. Read: <code>res.status</code>, <code>res.body.items[0].id</code>,
              <code>res.headers.content-type</code>.
            </p>
          {:else if tab === "script"}
            {#if isHttp}
              <p class="hint">JetBrains scripts: <code>{"< {% … %}"}</code> before the request, <code>{"> {% … %}"}</code> after, with <code>client</code>, <code>request</code> and <code>response</code>.</p>
            {:else}
              <p class="hint">JavaScript, run in a sandbox (no files, network or processes). Use <code>bru</code>, <code>req</code> and <code>res</code> as in Bruno, or Postman's <code>pm</code>; <code>console.log</code> shows under Checks.</p>
            {/if}
            <h4>Before the request</h4>
            <textarea bind:value={req.script_pre} rows="8" spellcheck="false" aria-label="Pre-request script" placeholder={'bru.setVar("token", "...");'}></textarea>
            <h4>After the response</h4>
            <textarea bind:value={req.script_post} rows="8" spellcheck="false" aria-label="Post-response script"></textarea>
          {:else if tab === "tests"}
            <p class="hint">JavaScript tests, run after the response: each <code>test()</code> that fails is a failed check.</p>
            <textarea bind:value={req.tests} rows="14" spellcheck="false" aria-label="Tests"
              placeholder={'test("is ok", function () {\n  expect(res.status).to.equal(200);\n});'}></textarea>
          {:else if tab === "docs"}
            <textarea bind:value={req.docs} rows="14" aria-label="Docs" placeholder="Notes about this request, in Markdown."></textarea>
          {/if}
        </div>
      </div>
      <ResponsePane {result} {env} bind:tab={responseTab} />
    </div>
  </section>
{/if}

<style>
  .work { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; padding: 12px 16px 0; }
  .title-row { display: flex; align-items: center; gap: 8px; }
  .name { flex: 1; min-width: 0; border-color: transparent; background: none; font-size: 15px; font-weight: 600; padding: 0 6px; }
  .name:hover, .name:focus { border-color: var(--line); }
  .dirty { color: var(--accent); font-size: 12px; }
  .notes { margin: 6px 0 0; padding: 6px 10px 6px 26px; border-radius: 8px; background: var(--tint); color: var(--muted); font-size: 12.5px; }
  .urlbar {
    display: flex; align-items: center; margin-top: 8px; padding: 2px 2px 2px 4px;
    border: 1px solid var(--line); border-radius: 10px; background: var(--panel);
  }
  .urlbar:focus-within { border-color: var(--accent); }
  .verb { border: none; background: none; font: 700 13px var(--mono); padding: 0 6px; min-height: 38px; color: inherit; }
  .verb.get { color: #067647; } .verb.post { color: #b54708; } .verb.put, .verb.patch { color: #175cd3; } .verb.delete { color: var(--bad); }
  @media (prefers-color-scheme: dark) {
    .verb.get { color: #75e0a7; } .verb.post { color: #fec84b; } .verb.put, .verb.patch { color: #84caff; }
  }
  .icon { min-height: 28px; padding: 0 8px; font-size: 13px; }
  .code { border: none; background: none; color: var(--muted); font-family: var(--mono); }
  .send { min-height: 38px; padding: 0 22px; margin-left: 4px; }
  .split { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); margin-top: 10px; }
  .pane { min-height: 0; display: flex; flex-direction: column; padding-right: 16px; }
  /* Nine tabs: they wrap onto a second line in a narrow window. */
  .tabs { display: flex; flex-wrap: wrap; align-items: center; border-bottom: 1px solid var(--line); }
  [role="tab"] {
    min-height: 34px; padding: 0 7px; border: none; border-radius: 0; background: none; color: var(--muted);
    box-shadow: inset 0 -2px transparent; white-space: nowrap; flex: none;
  }
  [role="tab"][aria-selected="true"] { color: var(--ink); font-weight: 600; box-shadow: inset 0 -2px var(--accent); }
  sup { margin-left: 3px; font-size: 10px; color: var(--accent); }
  .pane-body { flex: 1; min-height: 0; overflow: auto; padding: 12px 2px 20px; }
  h4 { margin: 12px 0 6px; font-size: 13px; font-weight: 600; color: var(--muted); }
  h4:first-child { margin-top: 0; }
  .hint { margin: 8px 0; color: var(--muted); font-size: 13px; }
  .mode { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; color: var(--muted); }
  .fields { display: grid; gap: 8px; max-width: 520px; }
  .fields label { display: grid; grid-template-columns: 90px 1fr; align-items: center; gap: 8px; color: var(--muted); }
  .fields input, .fields select { font-family: var(--mono); min-height: 30px; }
  .path { border-collapse: collapse; width: 100%; }
  .path th { text-align: left; padding: 3px 10px 3px 0; width: 1%; white-space: nowrap; color: var(--muted); }
  .path input { width: 100%; min-height: 30px; font-family: var(--mono); font-size: 13px; }
  textarea {
    width: 100%; padding: 10px; border-radius: 8px; border: 1px solid var(--line); background: var(--panel);
    color: inherit; font: 13px/1.55 var(--mono); resize: vertical;
  }
  select { color: inherit; }
  .error-banner { margin: 16px; color: var(--bad); }
</style>
