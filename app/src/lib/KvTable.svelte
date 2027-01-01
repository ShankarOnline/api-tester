<script lang="ts">
  import { tick } from "svelte";
  import type { Kv } from "./types";

  // A name = value table where each row can be switched off without
  // deleting it, as in Bruno. There's always a blank row at the end:
  // typing in it adds a row.
  let {
    rows = $bindable(),
    label,
    nameLabel = "Name",
    valueLabel = "Value",
    namePlaceholder = "",
    valuePlaceholder = "",
    descriptions = false,
  }: {
    rows: Kv[];
    /** What the table is, for screen readers: "Headers", "Query parameters"… */
    label: string;
    nameLabel?: string;
    valueLabel?: string;
    namePlaceholder?: string;
    valuePlaceholder?: string;
    /** Show a Description column (the file can keep one per row). */
    descriptions?: boolean;
  } = $props();

  let draftName = $state("");
  let draftValue = $state("");
  let table: HTMLTableElement;

  async function promote(column: "name" | "value") {
    if (draftName === "" && draftValue === "") return;
    rows.push({ name: draftName, value: draftValue, enabled: true, description: "" });
    draftName = "";
    draftValue = "";
    await tick();
    const input = table.querySelector<HTMLInputElement>(`tbody tr:nth-last-child(2) input[data-col="${column}"]`);
    input?.focus();
    input?.setSelectionRange(input.value.length, input.value.length);
  }
</script>

<table aria-label={label} bind:this={table}>
  <thead>
    <tr>
      <th scope="col" class="narrow"><span class="visually-hidden">On</span></th>
      <th scope="col">{nameLabel}</th>
      <th scope="col">{valueLabel}</th>
      {#if descriptions}<th scope="col">Description</th>{/if}
      <th scope="col" class="narrow"><span class="visually-hidden">Remove</span></th>
    </tr>
  </thead>
  <tbody>
    {#each rows as row, i (i)}
      <tr class={{ off: !row.enabled }}>
        <td class="narrow">
          <input type="checkbox" bind:checked={row.enabled} aria-label={`Use ${row.name || `row ${i + 1}`}`}
            title={row.enabled ? "On: click to switch off (kept, not sent)" : "Off: click to switch on"} />
        </td>
        <td><input data-col="name" bind:value={row.name} aria-label={`${nameLabel} ${i + 1}`} spellcheck="false" /></td>
        <td><input data-col="value" bind:value={row.value} aria-label={`${valueLabel} ${i + 1}`} spellcheck="false" /></td>
        {#if descriptions}
          <td><input class="desc" value={row.description ?? ""} oninput={(e) => (row.description = e.currentTarget.value)}
            aria-label={`Description of ${row.name || `row ${i + 1}`}`} placeholder="What it's for" /></td>
        {/if}
        <td class="narrow">
          <button type="button" class="remove" aria-label={`Remove ${row.name || "row"}`} onclick={() => rows.splice(i, 1)}>×</button>
        </td>
      </tr>
    {/each}
    <tr class="draft">
      <td class="narrow"></td>
      <td><input bind:value={draftName} oninput={() => promote("name")} placeholder={namePlaceholder || `Add ${nameLabel.toLowerCase()}`}
        aria-label={`New ${nameLabel.toLowerCase()}`} spellcheck="false" /></td>
      <td><input bind:value={draftValue} oninput={() => promote("value")} placeholder={valuePlaceholder}
        aria-label={`New ${valueLabel.toLowerCase()}`} spellcheck="false" /></td>
      {#if descriptions}<td></td>{/if}
      <td class="narrow"></td>
    </tr>
  </tbody>
</table>

<style>
  table { width: 100%; border-collapse: collapse; }
  th {
    text-align: left; font-size: 12px; font-weight: 600; color: var(--muted);
    padding: 0 6px 4px; border-bottom: 1px solid var(--line);
  }
  td { padding: 3px 3px; }
  td:nth-child(2) { width: 38%; }
  .narrow { width: 1%; white-space: nowrap; }
  input:not([type="checkbox"]) { width: 100%; min-height: 30px; font-family: var(--mono); font-size: 13px; }
  input[type="checkbox"] { width: 16px; height: 16px; margin: 0 4px; accent-color: var(--accent); }
  .off input:not([type="checkbox"]) { color: var(--muted); text-decoration: line-through; }
  .draft input { border-style: dashed; background: transparent; }
  input.desc { font-family: inherit; color: var(--muted); }
  .remove { min-height: 30px; padding: 0 9px; border-color: transparent; background: none; color: var(--muted); font-size: 16px; }
  .remove:hover { color: var(--bad); }
  .visually-hidden {
    position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap;
  }
</style>
