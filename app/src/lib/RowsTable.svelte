<script lang="ts">
  import { tick } from "svelte";
  import type { Row } from "./types";

  // A name = value table. There is always a blank row at the end: typing
  // in it adds a row, as in Postman and Bruno.
  let {
    rows = $bindable(),
    label,
    nameLabel = "Name",
    valueLabel = "Value",
    namePlaceholder = "",
    valuePlaceholder = "",
    typed = false,
    newIsJson = false,
  }: {
    rows: Row[];
    /** What the table is, for screen readers: "Headers", "Query parameters"… */
    label: string;
    nameLabel?: string;
    valueLabel?: string;
    namePlaceholder?: string;
    valuePlaceholder?: string;
    /** Values may be JSON instead of text (a toggle per row). */
    typed?: boolean;
    /** New rows start as JSON (for checks on JSON values). */
    newIsJson?: boolean;
  } = $props();

  let draftName = $state("");
  let draftValue = $state("");
  let table: HTMLTableElement;

  /** The blank row became a real one: move what was typed, and the cursor, into it. */
  async function promote(column: "name" | "value") {
    if (draftName === "" && draftValue === "") return;
    rows.push({ name: draftName, value: draftValue, json: typed && newIsJson });
    draftName = "";
    draftValue = "";
    await tick();
    const input = table.querySelector<HTMLInputElement>(`tbody tr:nth-last-child(2) input[data-col="${column}"]`);
    input?.focus();
    input?.setSelectionRange(input.value.length, input.value.length);
  }

  /** "abc" when a JSON-typed value would be read as text, and so on. */
  function badJson(row: Row): boolean {
    if (!row.json) return false;
    try {
      JSON.parse(row.value);
      return false;
    } catch {
      return true;
    }
  }
</script>

<table aria-label={label} bind:this={table}>
  <thead>
    <tr>
      <th scope="col">{nameLabel}</th>
      <th scope="col">{valueLabel}</th>
      {#if typed}<th scope="col" class="narrow"><span class="visually-hidden">Type</span></th>{/if}
      <th scope="col" class="narrow"><span class="visually-hidden">Remove</span></th>
    </tr>
  </thead>
  <tbody>
    {#each rows as row, i (i)}
      <tr>
        <td><input data-col="name" bind:value={row.name} aria-label={`${nameLabel} ${i + 1}`} spellcheck="false" /></td>
        <td>
          <input data-col="value" bind:value={row.value} aria-label={`${valueLabel} ${i + 1}`} spellcheck="false"
            class={{ invalid: badJson(row) }} aria-invalid={badJson(row)}
            title={badJson(row) ? "Not valid JSON: put text in quotes, or switch to text" : undefined} />
        </td>
        {#if typed}
          <td class="narrow">
            <button type="button" class="kind" aria-pressed={row.json} onclick={() => (row.json = !row.json)}
              title={row.json ? "JSON value (number, true, [list], {object}): click for text" : "Text value: click for JSON"}>
              {row.json ? "{ }" : "abc"}
            </button>
          </td>
        {/if}
        <td class="narrow">
          <button type="button" class="remove" aria-label={`Remove ${row.name || "row"}`} onclick={() => rows.splice(i, 1)}>×</button>
        </td>
      </tr>
    {/each}
    <tr class="draft">
      <td><input bind:value={draftName} oninput={() => promote("name")} placeholder={namePlaceholder || `Add ${nameLabel.toLowerCase()}`}
        aria-label={`New ${nameLabel.toLowerCase()}`} spellcheck="false" /></td>
      <td><input bind:value={draftValue} oninput={() => promote("value")} placeholder={valuePlaceholder}
        aria-label={`New ${valueLabel.toLowerCase()}`} spellcheck="false" /></td>
      {#if typed}<td class="narrow"></td>{/if}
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
  td:first-child { width: 35%; }
  .narrow { width: 1%; white-space: nowrap; }
  input { width: 100%; min-height: 30px; font-family: var(--mono); font-size: 13px; }
  input.invalid { border-color: var(--bad); }
  .draft input { border-style: dashed; background: transparent; }
  .kind { min-height: 30px; padding: 0 8px; font-family: var(--mono); font-size: 12px; color: var(--muted); }
  .kind[aria-pressed="true"] { color: var(--accent); }
  .remove { min-height: 30px; padding: 0 9px; border-color: transparent; background: none; color: var(--muted); font-size: 16px; }
  .remove:hover { color: var(--bad); }
  .visually-hidden {
    position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap;
  }
</style>
