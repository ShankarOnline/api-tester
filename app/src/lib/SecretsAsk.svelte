<script lang="ts">
  // Asks before a save writes a secret into a file git commits. Shown by
  // App.svelte while secrets.svelte.ts has a question.
  import { asking } from "./secrets.svelte";

  let dialog: HTMLDialogElement;
  $effect(() => dialog.showModal());

  const many = $derived(asking.found.length > 1);
  // Esc and "Go back" answer no; "Save anyway" closes with "save".
  const answer = () => asking.answer?.(dialog.returnValue === "save");
</script>

<dialog bind:this={dialog} onclose={answer} aria-labelledby="secrets-title">
  <h2 id="secrets-title">{many ? "These look like secrets" : "This looks like a secret"}</h2>
  <p>Saving would write {many ? "them" : "it"} into a file that git commits, where {many ? "they stay" : "it stays"} in the history for everyone with the repository:</p>
  <ul>
    {#each asking.found as f}
      <li><code>{f.what}</code> <span class="line">line {f.line}</span></li>
    {/each}
  </ul>
  <p>To keep {many ? "them" : "it"} out: put the value in a <code>.env</code> file next to the collection (<code>NAME=value</code>, git-ignored) and write <code>{"{{process.env.NAME}}"}</code> here.</p>
  <form method="dialog">
    <button type="submit" value="save">Save anyway</button>
    <!-- svelte-ignore a11y_autofocus -->
    <button type="submit" value="back" class="primary" autofocus>Go back</button>
  </form>
</dialog>

<style>
  dialog {
    max-width: 480px; border: 1px solid var(--line); border-radius: 12px; padding: 24px;
    background: var(--panel, #fff); color: var(--ink); box-shadow: 0 20px 60px rgb(0 0 0 / 0.25);
  }
  dialog::backdrop { background: rgb(0 0 0 / 0.35); }
  h2 { margin: 0 0 8px; font-size: 20px; }
  p { line-height: 1.5; margin: 8px 0; }
  ul { margin: 8px 0; padding-left: 20px; }
  li { margin: 2px 0; }
  code { font-family: var(--mono); }
  .line { color: var(--muted); font-size: 13px; }
  form { display: flex; justify-content: flex-end; gap: 8px; margin: 16px 0 0; }
</style>
