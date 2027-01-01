<script lang="ts">
  // Help → About Hermetic: what it is, which version, its licence, and
  // where to read more. Links open in the browser (only the Help menu's).
  import { invoke } from "@tauri-apps/api/core";
  import { getVersion, getTauriVersion } from "@tauri-apps/api/app";

  let { onclose }: { onclose: () => void } = $props();

  let version = $state("");
  let tauri = $state("");
  void getVersion().then((v) => (version = v));
  void getTauriVersion().then((v) => (tauri = v));

  let dialog: HTMLDialogElement;
  $effect(() => dialog.showModal());

  const go = (id: string) => void invoke("open_help", { id });
</script>

<dialog bind:this={dialog} onclose={onclose} aria-labelledby="about-title">
  <div class="top">
    <svg viewBox="0 0 72 72" width="64" height="64" aria-hidden="true">
      <rect width="72" height="72" rx="16" fill="#4f46e5" />
      <g fill="none" stroke="#fff" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round">
        <rect x="21" y="13" width="30" height="8" rx="3" />
        <path d="M25 21v3a8 8 0 0 0-7 8v19a7 7 0 0 0 7 7h22a7 7 0 0 0 7-7V32a8 8 0 0 0-7-8v-3" />
        <path d="M28 41l6 6 11-12" />
      </g>
    </svg>
    <div>
      <h2 id="about-title">Hermetic</h2>
      <p class="version">Version {version}</p>
    </div>
  </div>
  <p>Hermetic tests APIs and webhooks from plain files you keep in git: Bruno collections, OpenCollection YAML, <code>.http</code> files and TOML. Tests run the same in this app, on the command line and in CI, with no account and no cloud.</p>
  <p class="small">Free software under the GNU General Public License, version 3 or later. Built with Rust and Tauri {tauri}; it includes work from Bruno and QuickJS-NG, under the MIT License.</p>
  <nav>
    <button type="button" class="link" onclick={() => go("help:site")}>Website</button>
    <button type="button" class="link" onclick={() => go("help:repo")}>Source code</button>
    <button type="button" class="link" onclick={() => go("help:releases")}>What's new</button>
    <button type="button" class="link" onclick={() => go("help:license")}>Licence</button>
    <button type="button" class="link" onclick={() => go("help:third-party")}>Third-party notices</button>
  </nav>
  <form method="dialog">
    <!-- svelte-ignore a11y_autofocus -->
    <button type="submit" class="primary" autofocus>Close</button>
  </form>
</dialog>

<style>
  dialog {
    max-width: 480px; border: 1px solid var(--line); border-radius: 12px; padding: 24px;
    background: var(--panel, #fff); color: var(--ink); box-shadow: 0 20px 60px rgb(0 0 0 / 0.25);
  }
  dialog::backdrop { background: rgb(0 0 0 / 0.35); }
  .top { display: flex; gap: 16px; align-items: center; margin-bottom: 12px; }
  h2 { margin: 0; font-size: 22px; }
  .version { margin: 2px 0 0; color: var(--muted); }
  p { line-height: 1.5; }
  .small { color: var(--muted); font-size: 13px; }
  nav { display: flex; flex-wrap: wrap; gap: 4px 16px; margin: 12px 0 20px; }
  .link { background: none; border: none; padding: 0; color: var(--accent); cursor: pointer; font: inherit; }
  .link:hover { text-decoration: underline; }
  form { display: flex; justify-content: flex-end; margin: 0; }
</style>
