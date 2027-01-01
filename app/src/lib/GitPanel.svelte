<script lang="ts">
  // The Git panel: what changed in the repository the collection is in,
  // each file's diff, and commit, pull and push. It drives the git
  // program on this machine, so commits are made the way git is set up
  // here (name, signing, hooks) and pull and push use its credentials.
  import { invoke } from "@tauri-apps/api/core";

  let { path, onclose }: { /** A file or folder in the repository. */ path: string; onclose: () => void } = $props();

  type Change = { path: string; state: "new" | "modified" | "deleted" | "renamed" | "conflict" };
  type Status = { root: string; branch: string | null; upstream: string | null; remote: string | null; ahead: number; behind: number; files: Change[] };
  type Found = { file: string; line: number; what: string };

  let dialog: HTMLDialogElement;
  $effect(() => dialog.showModal());

  let status = $state<Status | null>(null);
  let chosen = $state<Record<string, boolean>>({});
  let open = $state("");
  let diff = $state("");
  let message = $state("");
  let busy = $state("");
  let error = $state("");
  let said = $state("");
  let secrets = $state<Found[]>([]);

  const picked = $derived(status ? status.files.filter((f) => chosen[f.path]).map((f) => f.path) : []);
  const LETTER = { new: "A", modified: "M", deleted: "D", renamed: "R", conflict: "!" } as const;

  async function refresh() {
    error = "";
    try {
      const next = await invoke<Status>("git_status", { path });
      // Files seen before keep their tick; new ones start ticked.
      chosen = Object.fromEntries(next.files.map((f) => [f.path, chosen[f.path] ?? true]));
      status = next;
      if (!next.files.some((f) => f.path === open)) show(next.files[0]?.path ?? "");
    } catch (e) {
      error = String(e);
    }
  }
  refresh();

  async function show(file: string) {
    open = file;
    diff = "";
    if (!file || !status) return;
    try {
      const text = await invoke<string>("git_diff", { root: status.root, path: file });
      if (open === file) diff = text;
    } catch (e) {
      if (open === file) diff = String(e);
    }
  }

  /** Runs one git action, then reads the status again. */
  async function act(name: string, command: string, args: Record<string, unknown>): Promise<boolean> {
    if (!status || busy) return false;
    busy = name;
    error = said = "";
    secrets = [];
    let ok = true;
    try {
      said = (await invoke<string>(command, { root: status.root, ...args })).trim();
    } catch (e) {
      ok = false;
      const text = String(e);
      if (text.startsWith("secrets:")) secrets = JSON.parse(text.slice("secrets:".length));
      else error = text;
    }
    busy = "";
    await refresh();
    return ok;
  }

  async function commit(allowSecrets: boolean) {
    if (await act("commit", "git_commit", { paths: picked, message, allowSecrets })) message = "";
  }

  // A diff line's colour: added, removed, a place marker, or plain.
  const kind = (line: string) =>
    line.startsWith("+") && !line.startsWith("+++") ? "add"
    : line.startsWith("-") && !line.startsWith("---") ? "del"
    : line.startsWith("@@") ? "at"
    : /^(diff |index |--- |\+\+\+ |New file)/.test(line) ? "meta" : "";
</script>

<dialog bind:this={dialog} {onclose} aria-labelledby="git-title">
  <header>
    <h2 id="git-title">Git</h2>
    {#if status}
      <span class="branch" title={status.root}>{status.branch ?? "no branch"}</span>
      {#if status.upstream}
        <span class="muted" title="Commits to push, and to pull">{status.upstream} · ↑{status.ahead} ↓{status.behind}</span>
      {:else}
        <span class="muted">{status.remote ? `not pushed to ${status.remote} yet` : "no remote to pull from or push to"}</span>
      {/if}
    {/if}
    <span class="spacer"></span>
    <button type="button" onclick={refresh} disabled={!!busy}>Refresh</button>
    <button type="button" onclick={() => act("pull", "git_pull", {})} disabled={!!busy || !status?.upstream}>{busy === "pull" ? "Pulling…" : "Pull"}</button>
    <button type="button" onclick={() => act("push", "git_push", {})} disabled={!!busy || !status?.branch || (status.upstream ? status.ahead === 0 : !status.remote)}>{busy === "push" ? "Pushing…" : "Push"}</button>
    <form method="dialog"><button type="submit" aria-label="Close">Close</button></form>
  </header>

  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if said}<pre class="said" role="status">{said}</pre>{/if}
  {#if secrets.length}
    <div class="secrets" role="alert">
      <p><strong>{secrets.length > 1 ? "These look like secrets" : "This looks like a secret"}.</strong> Once committed {secrets.length > 1 ? "they stay" : "it stays"} in the history for everyone with the repository:</p>
      <ul>{#each secrets as f}<li><code>{f.file}</code>{f.line ? `, line ${f.line}` : ""}: {f.what}</li>{/each}</ul>
      <p>Put the value in a <code>.env</code> file and write <code>{"{{process.env.NAME}}"}</code> in its place, or untick the file.</p>
      <button type="button" onclick={() => commit(true)} disabled={!!busy}>Commit anyway</button>
    </div>
  {/if}

  {#if status && status.files.length === 0}
    <p class="clean">Nothing to commit: every file is as it was at the last commit.</p>
  {:else if status}
    <div class="body">
      <ul class="files" aria-label="Changed files">
        {#each status.files as f (f.path)}
          <li class={{ open: open === f.path }}>
            <input type="checkbox" bind:checked={chosen[f.path]} aria-label={`Include ${f.path} in the commit`} />
            <button type="button" class="file" onclick={() => show(f.path)} title={`${f.state}: ${f.path}`}>
              <span class={`st ${f.state}`} aria-hidden="true">{LETTER[f.state]}</span>
              <span class="name">{f.path}</span>
              <span class="visually-hidden">, {f.state}</span>
            </button>
          </li>
        {/each}
      </ul>
      <div class="diff" role="region" aria-label={`Changes in ${open}`} tabindex="-1">
        {#each diff.split("\n") as line, i (i)}<div class={kind(line)}>{line || " "}</div>{/each}
      </div>
    </div>
    <div class="commit">
      <!-- svelte-ignore a11y_autofocus -->
      <textarea bind:value={message} rows="2" autofocus placeholder="What changed, and why" aria-label="Commit message"
        onkeydown={(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); if (message.trim() && picked.length) commit(false); } }}></textarea>
      <button type="button" class="primary" onclick={() => commit(false)} disabled={!!busy || !message.trim() || picked.length === 0}>
        {busy === "commit" ? "Committing…" : `Commit ${picked.length} file${picked.length === 1 ? "" : "s"}`}
      </button>
    </div>
  {/if}
</dialog>

<style>
  dialog {
    width: min(1040px, 94vw); height: min(720px, 90vh); border: 1px solid var(--line); border-radius: 12px; padding: 18px 20px;
    background: var(--panel, #fff); color: var(--ink); box-shadow: 0 20px 60px rgb(0 0 0 / 0.25);
  }
  dialog[open] { display: flex; flex-direction: column; gap: 10px; }
  dialog::backdrop { background: rgb(0 0 0 / 0.35); }
  header { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 20px; }
  .branch { font: 600 13px var(--mono); padding: 3px 8px; border: 1px solid var(--line); border-radius: 999px; }
  .muted { color: var(--muted); font-size: 13px; }
  .spacer { flex: 1; }
  header form { margin: 0; }
  .error { margin: 0; color: var(--bad); white-space: pre-wrap; }
  .said { margin: 0; padding: 8px 10px; border-radius: 8px; background: var(--tint); font: 12.5px/1.5 var(--mono); white-space: pre-wrap; max-height: 90px; overflow: auto; }
  .secrets { border: 1px solid var(--bad); border-radius: 8px; padding: 10px 12px; }
  .secrets p { margin: 0 0 6px; line-height: 1.5; }
  .secrets ul { margin: 0 0 6px; padding-left: 20px; }
  .clean { margin: 30px 0; text-align: center; color: var(--muted); }
  .body { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(200px, 300px) minmax(0, 1fr); gap: 12px; }
  .files { margin: 0; padding: 0; list-style: none; overflow: auto; border: 1px solid var(--line); border-radius: 8px; }
  .files li { display: flex; align-items: center; gap: 6px; padding: 0 8px; }
  .files li.open { background: var(--tint); }
  .file { flex: 1; min-width: 0; display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 0; border: none; background: none; text-align: left; color: inherit; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; font-size: 13px; }
  .st { flex: none; width: 1.2em; text-align: center; font: 700 12px var(--mono); }
  .st.new { color: var(--good); } .st.modified { color: var(--accent); } .st.deleted, .st.conflict { color: var(--bad); } .st.renamed { color: var(--muted); }
  .diff { overflow: auto; border: 1px solid var(--line); border-radius: 8px; padding: 8px 0; font: 12.5px/1.55 var(--mono); }
  .diff div { padding: 0 12px; white-space: pre; min-width: max-content; }
  .diff .add { background: rgb(46 160 67 / 0.16); }
  .diff .del { background: rgb(248 81 73 / 0.16); }
  .diff .at { color: var(--accent); }
  .diff .meta { color: var(--muted); }
  .commit { display: flex; gap: 10px; align-items: flex-end; }
  .commit textarea { flex: 1; font: 14px/1.4 inherit; resize: vertical; }
  .visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
