<script lang="ts">
  // The fields of the auth modes that take more than a header: Digest,
  // OAuth 2 and AWS Signature. Used by the request editor and the folder
  // settings. Names are Bruno's; .toml and .http files get their own
  // names for them when they are saved.
  import type { Kv } from "./types";

  let { mode, rows = $bindable() }: { mode: string; rows: Kv[] } = $props();

  const get = (name: string) => rows.find((r) => r.name === name)?.value ?? "";
  function set(name: string, value: string) {
    const row = rows.find((r) => r.name === name);
    if (row) row.value = value;
    else rows.push({ name, value, enabled: true, description: "" });
  }
</script>

{#if mode === "digest"}
  <div class="fields">
    <label>Username <input value={get("username")} oninput={(e) => set("username", e.currentTarget.value)} spellcheck="false" /></label>
    <label>Password <input value={get("password")} oninput={(e) => set("password", e.currentTarget.value)} spellcheck="false" placeholder={"{{password}}"} /></label>
  </div>
  <p class="hint">Sent when the server asks: Hermetic answers its 401 challenge (MD5 or SHA-256) and sends the request again.</p>
{:else if mode === "oauth2"}
  <div class="fields">
    <label>Grant
      <select value={get("grant_type") || "client_credentials"} onchange={(e) => set("grant_type", e.currentTarget.value)}>
        <option value="client_credentials">Client credentials</option>
        <option value="password">Password</option>
        <option value="authorization_code">Authorization code (sign in in the browser)</option>
      </select>
    </label>
    {#if get("grant_type") === "authorization_code"}
      <label>Authorization URL <input value={get("authorization_url")} oninput={(e) => set("authorization_url", e.currentTarget.value)} spellcheck="false" placeholder="https://auth.example.com/authorize" /></label>
      <label>Callback URL <input value={get("callback_url")} oninput={(e) => set("callback_url", e.currentTarget.value)} spellcheck="false" placeholder="http://127.0.0.1:7777/callback" /></label>
    {/if}
    <label>Access token URL <input value={get("access_token_url")} oninput={(e) => set("access_token_url", e.currentTarget.value)} spellcheck="false" placeholder="https://auth.example.com/oauth/token" /></label>
    <label>Client ID <input value={get("client_id")} oninput={(e) => set("client_id", e.currentTarget.value)} spellcheck="false" /></label>
    <label>Client secret <input value={get("client_secret")} oninput={(e) => set("client_secret", e.currentTarget.value)} spellcheck="false" placeholder={"{{client_secret}}"} /></label>
    {#if get("grant_type") === "password"}
      <label>Username <input value={get("username")} oninput={(e) => set("username", e.currentTarget.value)} spellcheck="false" /></label>
      <label>Password <input value={get("password")} oninput={(e) => set("password", e.currentTarget.value)} spellcheck="false" placeholder={"{{password}}"} /></label>
    {/if}
    <label>Scope <input value={get("scope")} oninput={(e) => set("scope", e.currentTarget.value)} spellcheck="false" placeholder="read write" /></label>
    {#if get("grant_type") === "authorization_code"}
      <label>PKCE
        <select value={get("pkce") || "false"} onchange={(e) => set("pkce", e.currentTarget.value)}>
          <option value="true">On (S256)</option>
          <option value="false">Off</option>
        </select>
      </label>
      <label>State <input value={get("state")} oninput={(e) => set("state", e.currentTarget.value)} spellcheck="false" placeholder="(random)" /></label>
    {/if}
    <label>Send the client ID and secret
      <select value={get("credentials_placement") || "body"} onchange={(e) => set("credentials_placement", e.currentTarget.value)}>
        <option value="body">In the body</option>
        <option value="basic_auth_header">As Basic auth</option>
      </select>
    </label>
    <label>Send the token
      <select value={get("token_placement") || "header"} onchange={(e) => set("token_placement", e.currentTarget.value)}>
        <option value="header">In the Authorization header</option>
        <option value="url">In the URL (access_token)</option>
      </select>
    </label>
    {#if get("token_placement") !== "url"}
      <label>Header prefix <input value={get("token_header_prefix")} oninput={(e) => set("token_header_prefix", e.currentTarget.value)} spellcheck="false" placeholder="Bearer" /></label>
    {/if}
  </div>
  {#if get("grant_type") === "authorization_code"}
    <p class="hint">The first time, the browser opens to sign in and comes back to the callback URL, where Hermetic listens (register it with the provider). The token is kept in your cache folder, not the collection, and refreshed when it runs out.</p>
  {:else}
    <p class="hint">Hermetic fetches a token before the request and keeps it until it runs out, so a run asks once.</p>
  {/if}
{:else if mode === "awsv4"}
  <div class="fields">
    <label>Access key ID <input value={get("accessKeyId")} oninput={(e) => set("accessKeyId", e.currentTarget.value)} spellcheck="false" placeholder={"{{aws_access_key_id}}"} /></label>
    <label>Secret access key <input value={get("secretAccessKey")} oninput={(e) => set("secretAccessKey", e.currentTarget.value)} spellcheck="false" placeholder={"{{aws_secret_access_key}}"} /></label>
    <label>Session token <input value={get("sessionToken")} oninput={(e) => set("sessionToken", e.currentTarget.value)} spellcheck="false" placeholder="(optional)" /></label>
    <label>Service <input value={get("service")} oninput={(e) => set("service", e.currentTarget.value)} spellcheck="false" placeholder="execute-api, s3, lambda…" /></label>
    <label>Region <input value={get("region")} oninput={(e) => set("region", e.currentTarget.value)} spellcheck="false" placeholder="eu-west-2" /></label>
  </div>
  <p class="hint">Signed with AWS Signature Version 4 as it is sent.</p>
{/if}

<style>
  .fields { display: grid; gap: 8px; max-width: 560px; }
  .fields label { display: grid; grid-template-columns: minmax(90px, 130px) minmax(0, 1fr); align-items: center; gap: 8px; color: var(--muted); }
  .fields input, .fields select { font-family: var(--mono); min-height: 30px; width: 100%; min-width: 0; box-sizing: border-box; }
  .hint { margin: 8px 0; color: var(--muted); font-size: 13px; }
</style>
