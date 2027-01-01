// Saving asks first when it would write a secret (a password, token or
// key) into a file that git commits. The app's save commands refuse with
// an error that starts "secrets:" and lists what they found; saveChecked
// shows the question (SecretsAsk.svelte) and saves again if told to.
import { invoke } from "@tauri-apps/api/core";

export type SecretFinding = { line: number; what: string };

/** The question on screen, if any: what was found, and how to answer. */
export const asking = $state<{ found: SecretFinding[]; answer: ((save: boolean) => void) | null }>({
  found: [],
  answer: null,
});

/** Runs a save command; asks before it writes a secret. Throws what to
 * show after "Not saved:" when the answer is no. */
export async function saveChecked<T>(command: string, args: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, { ...args, allowSecrets: false });
  } catch (e) {
    const text = String(e);
    if (!text.startsWith("secrets:")) throw e;
    const found = JSON.parse(text.slice("secrets:".length)) as SecretFinding[];
    const save = await new Promise<boolean>((resolve) => {
      asking.found = found;
      asking.answer = resolve;
    });
    asking.answer = null;
    if (!save) {
      throw "it has a secret written out. Put the value in a .env file (NAME=value) and write {{process.env.NAME}} in its place.";
    }
    return await invoke<T>(command, { ...args, allowSecrets: true });
  }
}
