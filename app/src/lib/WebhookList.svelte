<script lang="ts">
  import type { Webhook } from "./types";

  let { webhooks, selectedId, onselect, empty }: {
    webhooks: Webhook[];
    selectedId: number | null;
    onselect: (id: number) => void;
    /** Shown when the list is empty. */
    empty: string;
  } = $props();

  const time = (ms: number) =>
    new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

  function size(bytes: number) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }
</script>

<ul>
  {#each webhooks as w (w.id)}
    <li>
      <button type="button" class={{ selected: w.id === selectedId }} aria-current={w.id === selectedId}
        onclick={() => onselect(w.id)}>
        <span class="method">{w.method}</span>
        <span class="path">{w.path}</span>
        <span class="meta">{w.receivedMs === null ? w.from : time(w.receivedMs)} · {size(w.size)}</span>
      </button>
    </li>
  {:else}
    <li class="none">{empty}</li>
  {/each}
</ul>

<style>
  ul { list-style: none; margin: 0; padding: 0; overflow: auto; flex: 1; }
  button {
    width: 100%; display: grid; grid-template-columns: 36px 1fr; column-gap: 8px; text-align: left;
    padding: 10px 12px; border: none; border-bottom: 1px solid var(--line); border-radius: 0; background: none;
  }
  button:hover { background: var(--tint); }
  button.selected { background: var(--tint); box-shadow: inset 3px 0 var(--accent); }
  .method { font-family: var(--mono); font-size: 12px; font-weight: 700; color: var(--accent); }
  .path { font-family: var(--mono); font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .meta { grid-column: 2; color: var(--muted); font-size: 12px; }
  .none { padding: 16px 12px; color: var(--muted); }
</style>
