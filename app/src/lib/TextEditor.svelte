<script lang="ts">
  // The Editor screen: a plain text editor with syntax highlighting, for a
  // quick edit of any file (HTML, JavaScript, Rust, Markdown, JSON, YAML,
  // TOML and a hundred more) without leaving Hermetic. CodeMirror 6 does
  // the editing; each open file keeps its own undo history.
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { saveChecked } from "./secrets.svelte";
  import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { EditorView, keymap } from "@codemirror/view";
  import { Compartment, EditorState, Text, type Extension } from "@codemirror/state";
  import { indentWithTab } from "@codemirror/commands";
  import { LanguageDescription } from "@codemirror/language";
  import { languages } from "@codemirror/language-data";
  import { oneDark } from "@codemirror/theme-one-dark";
  import { markdown } from "@codemirror/lang-markdown";
  import { basicSetup } from "codemirror";

  let {
    active = false,
    unsaved = $bindable(false),
    onquit,
  }: {
    active?: boolean;
    /** Some file has changes that aren't saved. */
    unsaved?: boolean;
    onquit: () => void;
  } = $props();

  /** An open file (or a new one, not saved yet: no path). */
  type Doc = { id: number; path: string | null; name: string; lang: string; crlf: boolean; bom: boolean; dirty: boolean };
  let docs = $state<Doc[]>([]);
  let current = $state<number | null>(null);
  const doc = $derived(docs.find((d) => d.id === current) ?? null);
  // Not reactive: CodeMirror's own objects.
  const states = new Map<number, EditorState>();
  const savedText = new Map<number, Text>();
  let nextId = 1;
  let untitled = 1;

  $effect(() => {
    unsaved = docs.some((d) => d.dirty);
  });

  let cursor = $state({ line: 1, col: 1, selected: 0 });
  let wrap = $state(localStorage.getItem("editor:wrap") === "1");
  $effect(() => localStorage.setItem("editor:wrap", wrap ? "1" : "0"));
  let message = $state<{ text: string; bad: boolean } | null>(null);
  /** A file (or, with null, all of them) that would lose changes, waiting for an answer. */
  let asking = $state<{ id: number | null; then: "close" | "quit" } | null>(null);
  const askingDoc = $derived(asking?.id != null ? docs.find((x) => x.id === asking!.id) : null);

  const dark = window.matchMedia("(prefers-color-scheme: dark)");
  let isDark = $state(dark.matches);
  dark.addEventListener("change", (e) => (isDark = e.matches));

  const langSlot = new Compartment();
  const themeSlot = new Compartment();
  const wrapSlot = new Compartment();
  const look = EditorView.theme({
    "&": { height: "100%", fontSize: "13.5px" },
    ".cm-scroller": { fontFamily: "var(--mono)", lineHeight: "1.55" },
    ".cm-gutters": { borderRight: "1px solid var(--line)" },
  });
  const theme = (): Extension => (isDark ? oneDark : []);
  const wrapping = (): Extension => (wrap ? EditorView.lineWrapping : []);

  const names = [...languages.map((l) => l.name)].sort((a, b) => a.localeCompare(b));

  let host: HTMLDivElement;
  let view: EditorView | null = null;

  function newState(id: number, text: string): EditorState {
    return EditorState.create({
      doc: text,
      extensions: [
        basicSetup,
        keymap.of([indentWithTab]),
        look,
        langSlot.of([]),
        themeSlot.of(theme()),
        wrapSlot.of(wrapping()),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) {
            const saved = savedText.get(id);
            const d = docs.find((x) => x.id === id);
            if (d && saved) d.dirty = u.state.doc.length !== saved.length || !u.state.doc.eq(saved);
          }
          if (u.docChanged || u.selectionSet) showCursor(u.state);
        }),
      ],
    });
  }

  function showCursor(state: EditorState) {
    const head = state.selection.main.head;
    const line = state.doc.lineAt(head);
    const selected = state.selection.ranges.reduce((n, r) => n + r.to - r.from, 0);
    cursor = { line: line.number, col: head - line.from + 1, selected };
  }

  /** Which language a file name means, or "" for plain text. */
  function langFor(name: string): string {
    return LanguageDescription.matchFilename(languages, name)?.name ?? "";
  }

  async function setLang(id: number, name: string) {
    const d = docs.find((x) => x.id === id);
    if (!d) return;
    d.lang = name;
    const found = languages.find((l) => l.name === name);
    // Markdown highlights the code in its ``` blocks too.
    const support = name === "Markdown" ? markdown({ codeLanguages: languages }) : found ? await found.load() : [];
    const effect = langSlot.reconfigure(support);
    if (id === current && view) view.dispatch({ effects: effect });
    else {
      const s = states.get(id);
      if (s) states.set(id, s.update({ effects: effect }).state);
    }
  }

  function show(id: number) {
    if (!view) return;
    if (current !== null && current !== id && states.has(current)) states.set(current, view.state);
    current = id;
    const state = states.get(id)!;
    view.setState(state);
    // The look may have changed while it was away.
    view.dispatch({ effects: [themeSlot.reconfigure(theme()), wrapSlot.reconfigure(wrapping())] });
    showCursor(view.state);
    remember();
    view.focus();
  }

  function add(path: string | null, name: string, text: string, crlf = false, bom = false): number {
    const id = nextId++;
    states.set(id, newState(id, text));
    savedText.set(id, Text.of(text.split("\n")));
    docs.push({ id, path, name, lang: "", crlf, bom, dirty: false });
    const lang = langFor(name);
    if (lang) void setLang(id, lang);
    return id;
  }

  const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

  export function newFile() {
    show(add(null, `Untitled-${untitled++}`, ""));
  }

  async function openPath(path: string, quiet = false): Promise<number | null> {
    const there = docs.find((d) => d.path === path);
    if (there) return there.id;
    try {
      const f = await invoke<{ path: string; text: string; crlf: boolean; bom: boolean }>("read_text", { path });
      return add(f.path, baseName(f.path), f.text, f.crlf, f.bom);
    } catch (e) {
      if (!quiet) message = { text: String(e), bad: true };
      return null;
    }
  }

  export async function openFiles(paths?: string[]) {
    if (!paths) {
      const picked = await open({ multiple: true, title: "Open files to edit" });
      if (!picked) return;
      paths = Array.isArray(picked) ? picked : [picked];
    }
    let last: number | null = null;
    for (const p of paths) last = (await openPath(p)) ?? last;
    if (last !== null) show(last);
  }

  function textOf(id: number): string {
    return (id === current && view ? view.state : states.get(id)!).doc.toString();
  }

  async function saveDoc(id: number, as = false): Promise<boolean> {
    const d = docs.find((x) => x.id === id);
    if (!d) return false;
    let path = d.path;
    if (!path || as) {
      const picked = await saveDialog({ title: `Save ${d.name} as…`, defaultPath: d.path ?? d.name });
      if (!picked) return false;
      path = picked;
    }
    const text = textOf(id);
    try {
      await saveChecked("write_text", { path, text, crlf: d.crlf, bom: d.bom });
    } catch (e) {
      message = { text: `Not saved: ${e}`, bad: true };
      return false;
    }
    const renamed = path !== d.path;
    d.path = path;
    d.name = baseName(path);
    d.dirty = false;
    savedText.set(id, Text.of(text.split("\n")));
    if (renamed && !d.lang) {
      const lang = langFor(d.name);
      if (lang) void setLang(id, lang);
    }
    message = { text: `Saved ${path}`, bad: false };
    setTimeout(() => (message = null), 2500);
    remember();
    return true;
  }

  export const save = () => (current !== null ? saveDoc(current) : Promise.resolve(false));
  export const saveAs = () => (current !== null ? saveDoc(current, true) : Promise.resolve(false));

  function drop(id: number) {
    const i = docs.findIndex((d) => d.id === id);
    if (i < 0) return;
    docs.splice(i, 1);
    states.delete(id);
    savedText.delete(id);
    if (current === id) {
      current = null;
      const next = docs[i] ?? docs[i - 1];
      if (next) show(next.id);
      else remember();
    } else remember();
  }

  export function close(id = current) {
    if (id === null) return;
    const d = docs.find((x) => x.id === id);
    if (d?.dirty) asking = { id, then: "close" };
    else drop(id);
  }

  /** Quitting: asks first if a file has changes that aren't saved. */
  export function quit() {
    if (docs.some((d) => d.dirty)) asking = { id: null, then: "quit" };
    else onquit();
  }

  async function answer(choice: "save" | "discard" | "cancel") {
    const a = asking;
    asking = null;
    if (!a || choice === "cancel") return;
    const targets = a.id === null ? docs.filter((d) => d.dirty).map((d) => d.id) : [a.id];
    if (choice === "save") {
      for (const id of targets) if (!(await saveDoc(id))) return;
    }
    if (a.then === "close" && a.id !== null) drop(a.id);
    else onquit();
  }

  /** Reopens last time's files. */
  function remember() {
    localStorage.setItem("editor:files", JSON.stringify(docs.filter((d) => d.path).map((d) => d.path)));
    const d = docs.find((x) => x.id === current);
    if (d?.path) localStorage.setItem("editor:current", d.path);
  }

  // Once (onMount, not $effect: reopening files reads `docs`, and an
  // effect would run again each time it changed).
  onMount(() => {
    view = new EditorView({ parent: host, state: EditorState.create({ doc: "" }) });
    void (async () => {
      const paths: string[] = JSON.parse(localStorage.getItem("editor:files") ?? "[]");
      const last = localStorage.getItem("editor:current");
      let showId: number | null = null;
      for (const p of paths) {
        const id = await openPath(p, true);
        if (id !== null && (p === last || showId === null)) showId = id;
      }
      if (showId !== null) show(showId);
    })();
    return () => view?.destroy();
  });

  // The look follows the system's light or dark, and the Wrap switch.
  $effect(() => {
    const effects = [themeSlot.reconfigure(theme()), wrapSlot.reconfigure(wrapping())];
    view?.dispatch({ effects });
  });

  // Files dropped on the window open here (while this screen shows).
  $effect(() => {
    const stop = getCurrentWebview().onDragDropEvent((e) => {
      if (active && e.payload.type === "drop" && e.payload.paths.length) void openFiles(e.payload.paths);
    });
    return () => void stop.then((f) => f());
  });

  function keys(e: KeyboardEvent) {
    if (!active) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      void (e.shiftKey ? saveAs() : save());
    }
  }
</script>

<svelte:window onkeydown={keys} />

<div class={["editor", { gone: !active }]}>
  <div class="bar">
    <div class="tabs" role="tablist" aria-label="Open files">
      {#each docs as d (d.id)}
        <div class={["tab", { on: d.id === current }]} title={d.path ?? "Not saved yet"}>
          <button type="button" role="tab" aria-selected={d.id === current} class="name" onclick={() => show(d.id)}>{d.name}</button>
          <button type="button" class="x" aria-label={d.dirty ? `${d.name} has changes. Close it` : `Close ${d.name}`} onclick={() => close(d.id)}>
            <span class="dot" aria-hidden="true">{d.dirty ? "●" : "×"}</span>
          </button>
        </div>
      {/each}
    </div>
    <div class="actions">
      <button type="button" onclick={newFile} title="New file (Ctrl+N)">New</button>
      <button type="button" onclick={() => openFiles()} title="Open files (Ctrl+O)">Open…</button>
      <button type="button" class="primary" disabled={!doc} onclick={save} title="Save (Ctrl+S)">Save</button>
    </div>
  </div>

  {#if asking}
    <div class="ask" role="alertdialog" aria-label="Unsaved changes">
      <span>{askingDoc ? `${askingDoc.name} has changes that aren't saved.` : (() => { const n = docs.filter((x) => x.dirty).length; return n === 1 ? "A file has changes that aren't saved." : `${n} files have changes that aren't saved.`; })()}</span>
      <button type="button" class="primary" onclick={() => answer("save")}>Save</button>
      <button type="button" onclick={() => answer("discard")}>{asking.then === "quit" ? "Quit without saving" : "Don't save"}</button>
      <button type="button" onclick={() => answer("cancel")}>Cancel</button>
    </div>
  {/if}
  {#if message}
    <p class={["message", { bad: message.bad }]} role="status">
      {message.text}
      <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => (message = null)}>×</button>
    </p>
  {/if}

  <div class="body">
    <div class={["cm", { gone: !doc }]} bind:this={host}></div>
    {#if !doc}
      <div class="empty">
        <h2>Edit any file</h2>
        <p>HTML, JavaScript and TypeScript, Rust, Markdown, JSON, YAML, TOML, CSS, SQL, Python and a hundred more languages, highlighted. Find and replace with Ctrl+F.</p>
        <div class="buttons">
          <button type="button" class="primary" onclick={() => openFiles()}>Open a file…</button>
          <button type="button" onclick={newFile}>New file</button>
        </div>
        <p class="hint">Or drop files on the window.</p>
      </div>
    {/if}
  </div>

  {#if doc}
    <footer>
      <span>Ln {cursor.line}, Col {cursor.col}{cursor.selected ? ` (${cursor.selected} selected)` : ""}</span>
      <span class="spacer"></span>
      <label class="check"><input type="checkbox" bind:checked={wrap} /> Wrap</label>
      <span>{doc.crlf ? "CRLF" : "LF"}</span>
      <span>UTF-8{doc.bom ? " with BOM" : ""}</span>
      <label>
        <span class="visually-hidden">Language</span>
        <select value={doc.lang} onchange={(e) => setLang(doc!.id, e.currentTarget.value)}>
          <option value="">Plain text</option>
          {#each names as n (n)}<option value={n}>{n}</option>{/each}
        </select>
      </label>
    </footer>
  {/if}
</div>

<style>
  .editor { display: flex; flex-direction: column; flex: 1; min-height: 0; background: var(--panel); }
  .gone { display: none !important; }
  .bar { display: flex; align-items: flex-end; gap: 8px; border-bottom: 1px solid var(--line); background: var(--bg); padding: 6px 10px 0; }
  .tabs { display: flex; flex: 1; min-width: 0; overflow-x: auto; gap: 2px; }
  .tab { display: flex; align-items: center; border: 1px solid transparent; border-bottom: none; border-radius: 8px 8px 0 0; color: var(--muted); }
  .tab.on { background: var(--panel); border-color: var(--line); color: var(--ink); margin-bottom: -1px; padding-bottom: 1px; }
  .tab .name { border: none; background: none; padding: 6px 4px 6px 12px; min-height: 0; color: inherit; font: inherit; white-space: nowrap; max-width: 220px; overflow: hidden; text-overflow: ellipsis; }
  .tab .x { border: none; background: none; min-height: 0; padding: 4px 8px; color: var(--muted); border-radius: 4px; }
  .tab .x:hover { color: var(--ink); background: var(--tint); }
  .actions { display: flex; gap: 6px; padding-bottom: 6px; }
  .ask { display: flex; align-items: center; gap: 8px; padding: 8px 12px; background: var(--tint); border-bottom: 1px solid var(--line); }
  .ask span { flex: 1; }
  .message { margin: 0; padding: 6px 12px; border-bottom: 1px solid var(--line); color: var(--good); display: flex; justify-content: space-between; }
  .message.bad { color: var(--bad); }
  .dismiss { border: none; background: none; min-height: 0; padding: 0 4px; color: inherit; }
  .body { flex: 1; min-height: 0; position: relative; display: flex; }
  .cm { flex: 1; min-width: 0; min-height: 0; }
  .cm :global(.cm-editor) { height: 100%; }
  .cm :global(.cm-editor.cm-focused) { outline: none; }
  .empty { margin: auto; max-width: 520px; text-align: center; color: var(--muted); padding: 24px; }
  .empty h2 { color: var(--ink); margin-top: 0; }
  .empty p { line-height: 1.5; }
  .buttons { display: flex; gap: 8px; justify-content: center; margin-top: 16px; }
  .hint { font-size: 13px; }
  footer { display: flex; align-items: center; gap: 16px; padding: 3px 12px; border-top: 1px solid var(--line); background: var(--bg); color: var(--muted); font-size: 12.5px; }
  footer select { min-height: 24px; font-size: 12.5px; padding: 0 4px; }
  .spacer { flex: 1; }
  .check { display: flex; align-items: center; gap: 4px; }
  .visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
