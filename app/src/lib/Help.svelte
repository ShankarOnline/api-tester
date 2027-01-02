<script lang="ts">
  // The Help screen: the handbook, which is compiled into the app (the
  // same Markdown pages as the repository's docs, for this version). It
  // needs no network. Links between pages stay here; a web address opens
  // in the browser, and only one the handbook itself links to.
  import { invoke } from "@tauri-apps/api/core";
  import { save } from "@tauri-apps/plugin-dialog";
  import { getVersion } from "@tauri-apps/api/app";
  import { tick } from "svelte";

  type Entry = { id: string; title: string };
  type Heading = { level: number; id: string; text: string };
  type Page = { id: string; title: string; html: string; headings: Heading[] };
  type Hit = { id: string; title: string; heading: string; heading_text: string; line: string };

  let { hidden = false }: { hidden?: boolean } = $props();

  let contents = $state<Entry[]>([]);
  let page = $state<Page | null>(null);
  let query = $state("");
  let hits = $state<Hit[]>([]);
  let message = $state<{ text: string; bad: boolean } | null>(null);
  /** Pages looked at before this one, for Back. */
  let trail = $state<string[]>([]);
  let article = $state<HTMLElement>();
  let version = $state("");
  void getVersion().then((v) => (version = v));

  /** Shows a page, and a section of it: "docs/auth.md#basic". */
  export async function go(target: string, remember = true) {
    const [id, heading = ""] = target.split("#");
    if (page?.id !== id) {
      try {
        const next = await invoke<Page>("manual_page", { id });
        if (remember && page) trail.push(page.id);
        page = next;
        localStorage.setItem("helpPage", id);
      } catch (e) {
        message = { text: String(e), bad: true };
        return;
      }
    }
    await tick();
    const section = heading ? article?.querySelector(`[id="${CSS.escape(heading)}"]`) : null;
    if (section) section.scrollIntoView();
    else if (article) article.scrollTop = 0;
  }

  /** Shows a page the Help menu asked for, whatever was being searched. */
  export function open(target: string) {
    query = "";
    return go(target);
  }

  function back() {
    const last = trail.pop();
    if (last) void go(last, false);
  }

  /** Saves the whole handbook as one HTML file. */
  export async function saveAll() {
    const path = await save({
      title: "Save the handbook",
      defaultPath: "hermetic-handbook.html",
      filters: [{ name: "HTML", extensions: ["html"] }],
    });
    if (!path) return;
    try {
      await invoke("manual_save", { path });
      message = { text: `Saved ${path}. Open it in a browser; print it there to get a PDF.`, bad: false };
    } catch (e) {
      message = { text: String(e), bad: true };
    }
  }

  void invoke<Entry[]>("manual_contents").then((list) => {
    contents = list;
    if (!page) void go(localStorage.getItem("helpPage") ?? "README.md");
  });

  // Search as you type; a slow answer to an older query is dropped.
  let asked = 0;
  $effect(() => {
    const q = query.trim();
    const mine = ++asked;
    if (!q) {
      hits = [];
      return;
    }
    void invoke<Hit[]>("manual_search", { query: q }).then((found) => {
      if (mine === asked) hits = found;
    });
  });

  /** A click in the page: links go to another page, a section, or the browser. */
  function clicked(event: MouseEvent) {
    const a = (event.target as HTMLElement).closest("a");
    if (!a || !page) return;
    event.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (href.startsWith("doc:")) void go(href.slice(4));
    else if (href.startsWith("#")) void go(page.id + href);
    else invoke("manual_open", { url: href }).catch((e) => (message = { text: String(e), bad: true }));
  }

  /** The same page on the web: the newest version, if you'd sooner read that. */
  function online() {
    if (page) invoke("manual_online", { id: page.id }).catch((e) => (message = { text: String(e), bad: true }));
  }

  const sections = $derived(page?.headings.filter((h) => h.level === 2) ?? []);
</script>

<main class={["help", { gone: hidden }]}>
  <nav aria-label="Handbook">
    <div class="tools">
      <input type="search" placeholder="Search the handbook" bind:value={query} aria-label="Search the handbook" />
    </div>
    {#if query.trim()}
      <p class="count">{hits.length === 0 ? "Nothing found." : hits.length === 60 ? "The first 60 places:" : `${hits.length} place${hits.length === 1 ? "" : "s"}:`}</p>
      <ul class="hits">
        {#each hits as hit}
          <li>
            <button type="button" onclick={() => go(hit.heading ? `${hit.id}#${hit.heading}` : hit.id)}>
              <span class="where">{hit.title}{hit.heading_text && hit.heading_text !== hit.title ? ` · ${hit.heading_text}` : ""}</span>
              <span class="line">{hit.line}</span>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <ul class="pages">
        {#each contents as entry}
          <li>
            <button type="button" class={{ current: entry.id === page?.id }} aria-current={entry.id === page?.id ? "page" : undefined} onclick={() => go(entry.id)}>{entry.title}</button>
            {#if entry.id === page?.id && sections.length > 1}
              <ul class="sections">
                {#each sections as h}
                  <li><button type="button" onclick={() => go(`${entry.id}#${h.id}`)}>{h.text}</button></li>
                {/each}
              </ul>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
    <div class="foot">
      <button type="button" onclick={saveAll} title="The whole handbook as one HTML file, to keep, send or print to PDF">Save as HTML…</button>
    </div>
  </nav>

  <section class="reader" aria-label={page?.title ?? "Handbook"}>
    <div class="bar">
      <button type="button" onclick={back} disabled={trail.length === 0}>← Back</button>
      <span class="title">{page?.title ?? ""}</span>
      <span class="source">Built in · version {version}</span>
      {#if message}
        <span class={["message", { bad: message.bad }]} role="status">{message.text}</span>
        <button type="button" class="dismiss" onclick={() => (message = null)} aria-label="Dismiss">×</button>
      {/if}
      <button type="button" class="online" onclick={online} title="Open this page on the web, in your browser: the newest version (needs the internet)">Read online ↗</button>
    </div>
    <!-- Links inside the page are real links (keyboard and all); the
         click is caught here to decide where each one goes. -->
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
    <article class="doc" bind:this={article} onclick={clicked}>
      <!-- Our own Markdown, rendered by the engine with raw HTML dropped. -->
      {@html page?.html ?? ""}
    </article>
  </section>
</main>

<style>
  .help { flex: 1; min-height: 0; display: flex; }
  .help.gone { display: none; }
  nav { width: 300px; flex: none; display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); background: var(--panel); }
  .tools { padding: 10px; border-bottom: 1px solid var(--line); }
  .tools input { width: 100%; }
  ul { list-style: none; margin: 0; padding: 0; }
  .pages, .hits { flex: 1; overflow-y: auto; padding: 6px; }
  nav button { display: block; width: 100%; text-align: left; border: none; background: none; border-radius: 6px; padding: 6px 10px; color: var(--ink); min-height: 0; }
  nav button:hover { background: var(--bg); }
  .pages button.current { background: var(--tint); font-weight: 600; }
  .sections { padding: 2px 0 6px 14px; }
  .sections button { color: var(--muted); font-size: 13px; padding: 3px 10px; }
  .count { margin: 0; padding: 8px 14px 0; color: var(--muted); font-size: 13px; }
  .hits .where { display: block; font-size: 12px; color: var(--muted); }
  .hits .line { display: block; font-size: 13px; overflow-wrap: anywhere; }
  .foot { padding: 10px; border-top: 1px solid var(--line); }
  .foot button { border: 1px solid var(--line); background: var(--panel); text-align: center; min-height: 30px; }

  .reader { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .bar { display: flex; align-items: center; gap: 10px; padding: 8px 14px; border-bottom: 1px solid var(--line); background: var(--panel); }
  .bar .title { font-weight: 600; }
  .source { color: var(--muted); font-size: 13px; }
  .online { margin-left: auto; }
  .message { color: var(--good); font-size: 13px; overflow-wrap: anywhere; }
  .message.bad { color: var(--bad); }
  .dismiss { border: none; background: none; min-height: 0; padding: 0 6px; color: var(--muted); }
  .doc { flex: 1; overflow-y: auto; padding: 8px 40px 60px; line-height: 1.6; user-select: text; }
  .doc :global(> *) { max-width: 820px; }
  .doc :global(h1) { font-size: 26px; margin: 24px 0 12px; }
  .doc :global(h2) { font-size: 20px; margin: 32px 0 10px; padding-bottom: 4px; border-bottom: 1px solid var(--line); }
  .doc :global(h3) { font-size: 16px; margin: 24px 0 8px; }
  .doc :global(a) { color: var(--accent); }
  .doc :global(code) { font-family: var(--mono); font-size: 13px; background: var(--tint); padding: 1px 4px; border-radius: 4px; }
  .doc :global(pre) { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; overflow-x: auto; }
  .doc :global(pre code) { background: none; padding: 0; }
  .doc :global(table) { border-collapse: collapse; margin: 12px 0; display: block; overflow-x: auto; }
  .doc :global(th), .doc :global(td) { border: 1px solid var(--line); padding: 6px 10px; text-align: left; vertical-align: top; }
  .doc :global(th) { background: var(--panel); }
  .doc :global(blockquote) { margin: 12px 0; padding: 2px 14px; border-left: 4px solid var(--line); color: var(--muted); }
  .doc :global(li) { margin: 3px 0; }
  /* Screenshots and diagrams: compiled in, and written into the page. */
  .doc :global(img) { display: block; max-width: 100%; height: auto; margin: 14px 0; border: 1px solid var(--line); border-radius: 6px; background: #fff; }
</style>
