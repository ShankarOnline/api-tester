<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { saveChecked } from "./secrets.svelte";
  import KvTable from "./KvTable.svelte";
  import AuthExtra from "./AuthExtra.svelte";
  import type { FolderSettings, SettingsOpened } from "./types";

  // A collection's or folder's shared settings: the headers, variables and
  // auth every request below it gets (and, in a Hermetic collection, its
  // environments). Saved to collection.bru / folder.bru, opencollection.yml
  // / folder.yml, or hermetic.toml / folder.toml, changing only what changed.
  let {
    dir,
    name,
    dirty = $bindable(false),
    active = true,
    onsaved,
    onmessage,
    onclose,
  }: {
    dir: string;
    name: string;
    dirty?: boolean;
    /** Its screen shows: Ctrl+S is its. */
    active?: boolean;
    onsaved: () => void;
    onmessage: (text: string, bad?: boolean) => void;
    onclose: () => void;
  } = $props();

  let opened = $state<SettingsOpened | null>(null);
  let settings = $state<FolderSettings | null>(null);
  let saved = $state("");
  let error = $state<string | null>(null);
  let tab = $state<"headers" | "vars" | "auth" | "envs">("headers");

  async function load() {
    try {
      const got = await invoke<SettingsOpened>("folder_settings", { dir });
      settings = structuredClone(got.settings);
      opened = got;
      saved = JSON.stringify(settings);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }
  void load();

  $effect(() => {
    dirty = settings !== null && JSON.stringify(settings) !== saved;
  });

  export async function save(): Promise<boolean> {
    if (!settings) return true;
    try {
      await saveChecked("save_folder_settings", { dir, settings: $state.snapshot(settings) });
      saved = JSON.stringify(settings);
      onmessage("Saved");
      onsaved();
      return true;
    } catch (e) {
      onmessage(`Not saved: ${e}`, true);
      return false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (!active) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void save();
    }
  }

  function authField(field: string): string {
    return settings?.auth.find((r) => r.name === field)?.value ?? "";
  }
  function setAuthField(field: string, value: string) {
    if (!settings) return;
    const row = settings.auth.find((r) => r.name === field);
    if (row) row.value = value;
    else settings.auth.push({ name: field, value, enabled: true });
  }
  const AUTH_FIELDS: Record<string, string[]> = {
    basic: ["username", "password"], bearer: ["token"], apikey: ["key", "value", "placement"],
    digest: ["username", "password"],
    oauth2: ["grant_type", "access_token_url", "client_id", "client_secret", "scope", "credentials_placement", "token_placement", "token_header_prefix", "authorization_url", "callback_url", "state", "pkce"],
    awsv4: ["accessKeyId", "secretAccessKey", "sessionToken", "service", "region"],
  };
  const DEFAULTS: Record<string, string> = {
    placement: "header", grant_type: "client_credentials", credentials_placement: "body", token_placement: "header", token_header_prefix: "Bearer", callback_url: "http://127.0.0.1:7777/callback", pkce: "true",
  };
  let lastMode = "";
  $effect(() => {
    if (!settings) return;
    if (lastMode && settings.auth_mode !== lastMode) {
      settings.auth = (AUTH_FIELDS[settings.auth_mode] ?? []).map((f) => ({ name: f, value: DEFAULTS[f] ?? "", enabled: true }));
    }
    lastMode = settings.auth_mode;
  });

  const toml = $derived(opened?.format === "toml");
  const authModes = $derived<[string, string][]>([
    ...(opened?.top ? [] : ([["inherit", "Inherit from the folder above"]] as [string, string][])),
    ["none", "No auth"], ["basic", "Basic"], ["bearer", "Bearer token"],
    ...(toml ? [] : ([["apikey", "API key"]] as [string, string][])),
    ["digest", "Digest"], ["oauth2", "OAuth 2"], ["awsv4", "AWS Signature v4"],
  ]);
  const tabs = $derived<[typeof tab, string, number][]>(
    settings
      ? [
          ["headers", "Headers", settings.headers.length],
          ["vars", "Vars", settings.vars.length],
          ["auth", "Auth", settings.auth_mode === "none" || settings.auth_mode === "inherit" ? 0 : 1],
          ...(toml ? ([["envs", "Environments", settings.envs.length]] as [typeof tab, string, number][]) : []),
        ]
      : [],
  );

  let newEnv = $state("");
  function addEnv() {
    const n = newEnv.trim();
    if (!settings || !n || settings.envs.some((e) => e.name === n)) return;
    settings.envs.push({ name: n, vars: [] });
    newEnv = "";
  }
</script>

<svelte:window {onkeydown} />

<div class="work">
  <div class="title-row">
    <h2>{opened?.top ? "Collection settings" : "Folder settings"}: {name}</h2>
    {#if dirty}<span class="dirty" aria-label="unsaved">●</span>{/if}
    <button type="button" class="primary" disabled={!dirty} onclick={save}>Save</button>
    <button type="button" onclick={onclose}>Close</button>
  </div>
  {#if error}
    <p class="bad">{error}</p>
  {:else if settings && opened}
    <p class="hint file">Every request in {opened.top ? "the collection" : "this folder and the folders in it"} gets these. Saved to <code>{opened.file}</code>.</p>
    <div class="tabs" role="tablist">
      {#each tabs as [id, label, count] (id)}
        <button type="button" role="tab" aria-selected={tab === id} onclick={() => (tab = id)}>{label}{#if count}<sup>{count}</sup>{/if}</button>
      {/each}
    </div>
    <div class="pane-body">
      {#if tab === "headers"}
        <KvTable bind:rows={settings.headers} label="Headers" valuePlaceholder="value" descriptions={!toml} />
        <p class="hint">A request's own header of the same name wins{opened.top ? "" : ", and this folder's win over the collection's"}.</p>
      {:else if tab === "vars"}
        <KvTable bind:rows={settings.vars} label="Variables" valuePlaceholder="value" descriptions={!toml} />
        <p class="hint">Use them as <code>{"{{name}}"}</code>. An environment's value of the same name wins.</p>
      {:else if tab === "auth"}
        <label class="mode">Auth
          <select bind:value={settings.auth_mode}>
            {#each authModes as [id, label] (id)}<option value={id}>{label}</option>{/each}
            {#if !authModes.some(([id]) => id === settings!.auth_mode)}<option value={settings.auth_mode}>{settings.auth_mode} (not sent yet)</option>{/if}
          </select>
        </label>
        {#if settings.auth_mode === "basic"}
          <div class="fields">
            <label>Username <input value={authField("username")} oninput={(e) => setAuthField("username", e.currentTarget.value)} spellcheck="false" /></label>
            <label>Password <input value={authField("password")} oninput={(e) => setAuthField("password", e.currentTarget.value)} spellcheck="false" placeholder={"{{password}}"} /></label>
          </div>
        {:else if settings.auth_mode === "bearer"}
          <div class="fields">
            <label>Token <input value={authField("token")} oninput={(e) => setAuthField("token", e.currentTarget.value)} spellcheck="false" placeholder={"{{token}}"} /></label>
          </div>
        {:else if settings.auth_mode === "apikey"}
          <div class="fields">
            <label>Key <input value={authField("key")} oninput={(e) => setAuthField("key", e.currentTarget.value)} spellcheck="false" placeholder="x-api-key" /></label>
            <label>Value <input value={authField("value")} oninput={(e) => setAuthField("value", e.currentTarget.value)} spellcheck="false" placeholder={"{{api_key}}"} /></label>
            <label>Add to
              <select value={authField("placement") || "header"} onchange={(e) => setAuthField("placement", e.currentTarget.value)}>
                <option value="header">Header</option><option value="queryparams">Query parameters</option>
              </select>
            </label>
          </div>
        {:else if ["digest", "oauth2", "awsv4"].includes(settings.auth_mode)}
          <AuthExtra mode={settings.auth_mode} bind:rows={settings.auth} />
        {/if}
        <p class="hint">Requests set to inherit auth use this{toml ? "; a test sending its own Authorization header keeps it" : ""}.</p>
      {:else if tab === "envs"}
        {#each settings.envs as env, i (i)}
          <div class="env-head">
            <h4>{env.name}</h4>
            <button type="button" class="mini" aria-label={`Remove the ${env.name} environment`} onclick={() => settings!.envs.splice(i, 1)}>Remove</button>
          </div>
          <KvTable bind:rows={env.vars} label={`Variables of ${env.name}`} valuePlaceholder="value" />
        {/each}
        <form class="add-env" onsubmit={(e) => { e.preventDefault(); addEnv(); }}>
          <input bind:value={newEnv} placeholder="New environment, like staging" aria-label="New environment name" />
          <button type="submit" disabled={!newEnv.trim()}>Add</button>
        </form>
        <p class="hint">Pick one with the environment menu, or <code>--env NAME</code> on the command line. Every test file {opened.top ? "in the collection" : "in this folder"} can use it; a file's own values win.</p>
      {/if}
    </div>
  {/if}
</div>

<style>
  .work { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; padding: 12px 16px 0; }
  .title-row { display: flex; align-items: center; gap: 8px; }
  h2 { flex: 1; margin: 0; font-size: 15px; }
  .dirty { color: var(--accent); font-size: 12px; }
  .file code { word-break: break-all; }
  .tabs { display: flex; flex-wrap: wrap; align-items: center; border-bottom: 1px solid var(--line); }
  [role="tab"] {
    min-height: 34px; padding: 0 7px; border: none; border-radius: 0; background: none; color: var(--muted);
    box-shadow: inset 0 -2px transparent; white-space: nowrap;
  }
  [role="tab"][aria-selected="true"] { color: var(--ink); font-weight: 600; box-shadow: inset 0 -2px var(--accent); }
  sup { margin-left: 3px; font-size: 10px; color: var(--accent); }
  .pane-body { flex: 1; min-height: 0; overflow: auto; padding: 12px 2px 20px; max-width: 760px; }
  .hint { margin: 8px 0; color: var(--muted); font-size: 13px; }
  .mode { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; color: var(--muted); }
  .fields { display: grid; gap: 8px; max-width: 520px; }
  .fields label { display: grid; grid-template-columns: 90px 1fr; align-items: center; gap: 8px; color: var(--muted); }
  .fields input, .fields select { font-family: var(--mono); min-height: 30px; }
  select { color: inherit; }
  .env-head { display: flex; align-items: center; gap: 8px; margin-top: 14px; }
  .env-head h4 { margin: 0; font-size: 13px; }
  .mini { min-height: 24px; padding: 0 6px; font-size: 12px; }
  .add-env { display: flex; gap: 6px; margin-top: 14px; max-width: 420px; }
  .add-env input { flex: 1; min-height: 30px; }
  .bad { color: var(--bad); }
</style>
