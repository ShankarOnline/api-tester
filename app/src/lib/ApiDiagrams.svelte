<script lang="ts">
  // API diagrams: runs a test file or a collection and shows three
  // diagrams of the API it calls (a sequence diagram of the run, the data
  // model, an overview of the services). The Rust side draws them; this
  // shows the pictures and saves the files.
  import { invoke } from "@tauri-apps/api/core";
  import { open } from "@tauri-apps/plugin-dialog";

  let { path, env = "", developer = false, onclose }: {
    /** The test file or the collection's folder to run. */
    path: string;
    env?: string;
    developer?: boolean;
    onclose: () => void;
  } = $props();

  type Picture = { name: string; svg: string; mermaid: string };
  type Drawn = { title: string; summary: string; pictures: Picture[] };

  let dialog: HTMLDialogElement;
  $effect(() => dialog.showModal());

  let drawn = $state<Drawn | null>(null);
  let busy = $state(true);
  let error = $state("");
  /** What was saved or copied, said under the buttons. */
  let said = $state("");
  let tab = $state(0);
  /** Show the Mermaid text instead of the picture. */
  let asText = $state(false);
  const shown = $derived(drawn?.pictures[tab] ?? null);

  async function draw() {
    busy = true;
    error = "";
    said = "";
    try {
      drawn = await invoke<Drawn>("api_diagrams", { path, env: env || null, developer });
      if (tab >= drawn.pictures.length) tab = 0;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  void draw();

  /** A picture as an address an <img> can show. Shown as an image, not
   *  put into the page as HTML, so nothing in it can run. */
  const address = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;

  async function saveFiles() {
    const dir = await open({ directory: true, title: "Save the diagrams in this folder" });
    if (typeof dir !== "string") return;
    try {
      const files = await invoke<string[]>("save_api_diagrams", { dir });
      said = `Saved ${files.length} files in ${dir}: ${files.join(", ")}`;
    } catch (e) {
      error = String(e);
    }
  }

  async function copyText() {
    if (!shown) return;
    await navigator.clipboard.writeText(shown.mermaid);
    said = `Copied the ${shown.name.toLowerCase()} diagram as Mermaid text.`;
  }
</script>

<dialog bind:this={dialog} {onclose} aria-labelledby="diagrams-title">
  <header>
    <h2 id="diagrams-title">API diagrams</h2>
    {#if drawn}<span class="muted">{drawn.title} · {drawn.summary}</span>{/if}
    <span class="spacer"></span>
    <button type="button" onclick={draw} disabled={busy} title="Run the tests again and draw again">{busy ? "Running…" : "Run again"}</button>
    <button type="button" onclick={copyText} disabled={!shown}>Copy as Mermaid</button>
    <button type="button" class="primary" onclick={saveFiles} disabled={!drawn || busy}
      title="Mermaid and PlantUML text, SVG pictures, and a .drawio file to open and edit">Save files…</button>
    <form method="dialog"><button type="submit" aria-label="Close">Close</button></form>
  </header>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if said}<p class="said">{said}</p>{/if}
  {#if drawn}
    <div class="tabs" role="tablist" aria-label="Diagrams">
      {#each drawn.pictures as p, i (p.name)}
        <button type="button" role="tab" aria-selected={tab === i} class={{ on: tab === i }} onclick={() => (tab = i)}>{p.name}</button>
      {/each}
      <span class="spacer"></span>
      <label class="text"><input type="checkbox" bind:checked={asText} /> Show as Mermaid text</label>
    </div>
    {#if shown}
      <div class="sheet" role="tabpanel" aria-label={shown.name}>
        {#if asText}
          <pre>{shown.mermaid}</pre>
        {:else}
          <img src={address(shown.svg)} alt={`${shown.name} diagram of ${drawn.title}`} />
        {/if}
      </div>
    {/if}
    <p class="muted small">Drawn from what the tests sent and got back. Tokens, passwords and keys are never shown. More in Help: Diagrams of your API.</p>
  {:else if busy}
    <p class="wait">Running the tests…</p>
  {/if}
</dialog>

<style>
  dialog {
    width: min(1100px, 94vw); height: min(760px, 90vh); border: 1px solid var(--line); border-radius: 12px; padding: 18px 20px;
    background: var(--panel, #fff); color: var(--ink); box-shadow: 0 20px 60px rgb(0 0 0 / 0.25);
  }
  dialog[open] { display: flex; flex-direction: column; gap: 10px; }
  dialog::backdrop { background: rgb(0 0 0 / 0.35); }
  header { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 20px; }
  .muted { color: var(--muted); font-size: 13px; }
  .small { margin: 0; }
  .spacer { flex: 1; }
  header form { margin: 0; }
  .error { margin: 0; color: var(--bad); white-space: pre-wrap; }
  .said { margin: 0; padding: 8px 10px; border-radius: 8px; background: var(--tint); font-size: 13px; overflow-wrap: anywhere; }
  .wait { margin: 40px 0; text-align: center; color: var(--muted); }
  .tabs { display: flex; align-items: center; gap: 4px; border-bottom: 1px solid var(--line); }
  .tabs button { border: none; border-bottom: 2px solid transparent; border-radius: 0; background: none; padding: 6px 12px; color: var(--muted); }
  .tabs button.on { color: var(--ink); border-bottom-color: var(--accent); font-weight: 600; }
  .text { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--muted); }
  /* The pictures are drawn on a white sheet, in light and dark alike. */
  .sheet { flex: 1; min-height: 0; overflow: auto; border: 1px solid var(--line); border-radius: 8px; background: #fff; padding: 8px; }
  .sheet img { display: block; max-width: none; }
  .sheet pre { margin: 0; color: #0f172a; font: 12.5px/1.55 var(--mono); }
</style>
