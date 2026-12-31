<script lang="ts">
  // A URL field that colours {{variables}}: known ones in the accent colour,
  // unknown ones in red. The colours are drawn on a layer behind the text
  // field, whose own text is transparent (the caret still shows).
  let {
    value = $bindable(),
    known,
    placeholder = "",
    label = "URL",
  }: { value: string; known: Set<string>; placeholder?: string; label?: string } = $props();

  let input: HTMLInputElement;
  let layer: HTMLDivElement;

  const parts = $derived.by(() => {
    const out: { text: string; kind: "" | "var" | "unknown" }[] = [];
    const re = /\{\{\s*([A-Za-z0-9_.$-]+)\s*\}\}/g;
    let last = 0;
    for (const m of value.matchAll(re)) {
      if (m.index! > last) out.push({ text: value.slice(last, m.index), kind: "" });
      out.push({ text: m[0], kind: known.has(m[1]) || m[1].startsWith("process.env.") ? "var" : "unknown" });
      last = m.index! + m[0].length;
    }
    if (last < value.length) out.push({ text: value.slice(last), kind: "" });
    return out;
  });

  const unknown = $derived(parts.filter((p) => p.kind === "unknown").map((p) => p.text));
  const sync = () => layer && input && (layer.scrollLeft = input.scrollLeft);
</script>

<div class="box">
  <div class="layer" bind:this={layer} aria-hidden="true">
    {#each parts as p, i (i)}<span class={p.kind}>{p.text}</span>{/each}
  </div>
  <input bind:this={input} bind:value aria-label={label} {placeholder} spellcheck="false" autocomplete="off"
    oninput={sync} onscroll={sync} onkeyup={sync} onclick={sync}
    title={unknown.length ? `Not set: ${unknown.join(", ")}` : undefined} />
</div>

<style>
  .box { position: relative; flex: 1; min-width: 0; display: flex; }
  .layer, input {
    font: 14px var(--mono); padding: 0 10px; letter-spacing: normal; white-space: pre;
  }
  .layer {
    position: absolute; inset: 0; display: flex; align-items: center; overflow: hidden;
    border: 1px solid transparent; pointer-events: none; color: var(--ink);
  }
  input {
    flex: 1; min-width: 0; min-height: 38px; border: none; background: transparent;
    color: transparent; caret-color: var(--ink);
  }
  input::placeholder { color: var(--muted); }
  input::selection { background: color-mix(in srgb, var(--accent) 35%, transparent); color: transparent; }
  .var { color: var(--good); }
  .unknown { color: var(--bad); text-decoration: underline wavy; text-underline-offset: 3px; }
</style>
