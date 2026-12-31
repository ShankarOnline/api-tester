<script lang="ts">
  // A response body with line numbers. JSON is laid out and coloured
  // (keys, strings, numbers, true/false/null); anything else is shown as it is.
  let { text }: { text: string } = $props();

  const MAX_LINES = 5000;

  type Token = { t: string; c: "" | "key" | "str" | "num" | "lit" };

  const lines = $derived.by(() => {
    let pretty = text;
    let json = false;
    try {
      pretty = JSON.stringify(JSON.parse(text), null, 2);
      json = true;
    } catch {
      // Not JSON: show it as it came.
    }
    const all = pretty.split("\n");
    const shown = all.slice(0, MAX_LINES).map((line) => (json ? tokens(line) : [{ t: line, c: "" as const }]));
    return { shown, more: all.length - shown.length };
  });

  function tokens(line: string): Token[] {
    const out: Token[] = [];
    const re = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false|null)\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g;
    let last = 0;
    for (const m of line.matchAll(re)) {
      if (m.index! > last) out.push({ t: line.slice(last, m.index), c: "" });
      if (m[1] !== undefined) {
        out.push({ t: m[1], c: m[2] ? "key" : "str" });
        if (m[2]) out.push({ t: m[2], c: "" });
      } else {
        out.push({ t: m[0], c: m[3] !== undefined ? "lit" : "num" });
      }
      last = m.index! + m[0].length;
    }
    if (last < line.length) out.push({ t: line.slice(last), c: "" });
    return out;
  }
</script>

<div class="code" role="region" aria-label="Response body" tabindex="-1">
  {#if text === ""}
    <p class="empty">(empty body)</p>
  {:else}
    <ol>
      {#each lines.shown as line, i (i)}
        <li><span class="ln" aria-hidden="true">{i + 1}</span><span class="tx">{#each line as tok, j (j)}<span class={tok.c}>{tok.t}</span>{/each}</span></li>
      {/each}
    </ol>
    {#if lines.more > 0}<p class="empty">… {lines.more} more lines not shown.</p>{/if}
  {/if}
</div>

<style>
  .code { font: 13px/1.6 var(--mono); }
  ol { margin: 0; padding: 0; list-style: none; }
  li { display: grid; grid-template-columns: 3.2em minmax(0, 1fr); column-gap: 14px; }
  .ln { text-align: right; color: var(--muted); opacity: .7; user-select: none; }
  .tx { white-space: pre-wrap; word-break: break-word; }
  .key { color: #175cd3; }
  .str { color: #067647; }
  .num { color: #c11574; }
  .lit { color: #b54708; }
  @media (prefers-color-scheme: dark) {
    .key { color: #84caff; } .str { color: #75e0a7; } .num { color: #f6b2d9; } .lit { color: #fdb022; }
  }
  .empty { margin: 0; color: var(--muted); }
</style>
