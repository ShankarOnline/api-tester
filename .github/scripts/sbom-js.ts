// Writes a CycloneDX bill of materials for the JavaScript packages that
// are bundled into the desktop app: the ones its `dependencies` need,
// read from app/bun.lock. (The Rust crates have their own, from
// cargo-cyclonedx.)
//
//   bun .github/scripts/sbom-js.ts app/bun.lock VERSION > app-js.cdx.json

type Entry = [string, string?, { dependencies?: Record<string, string>; optionalDependencies?: Record<string, string>; peerDependencies?: Record<string, string> }?, string?];

const [lockPath, version = "0.0.0"] = process.argv.slice(2);
if (!lockPath) {
  console.error("usage: bun sbom-js.ts path/to/bun.lock [version]");
  process.exit(2);
}
const lock = Bun.JSONC.parse(await Bun.file(lockPath).text()) as {
  workspaces: Record<string, { name?: string; dependencies?: Record<string, string> }>;
  packages: Record<string, Entry>;
};

/** A lock key as package names: "a/@scope/b" is ["a", "@scope/b"]. */
function names(key: string): string[] {
  const out: string[] = [];
  const parts = key.split("/");
  for (let i = 0; i < parts.length; i++) {
    out.push(parts[i].startsWith("@") ? `${parts[i]}/${parts[++i]}` : parts[i]);
  }
  return out;
}

/** The lock's key for `name` as the package at `from` gets it: its own
 * copy ("from/name") if it has one, else one further up, else the shared one. */
function resolve(name: string, from: string): string | null {
  const above = from ? names(from) : [];
  for (let n = above.length; n >= 0; n--) {
    const key = [...above.slice(0, n), name].join("/");
    if (key in lock.packages) return key;
  }
  return null;
}

const seen = new Set<string>();
const todo: string[] = [];
for (const name of Object.keys(lock.workspaces[""]?.dependencies ?? {})) {
  const key = resolve(name, "");
  if (key) todo.push(key);
}
while (todo.length) {
  const key = todo.pop()!;
  if (seen.has(key)) continue;
  seen.add(key);
  const needs = lock.packages[key][2] ?? {};
  for (const name of Object.keys({ ...needs.dependencies, ...needs.optionalDependencies, ...needs.peerDependencies })) {
    const next = resolve(name, key);
    if (next) todo.push(next);
  }
}

const components = [...seen]
  .map((key) => {
    const [spec, , , integrity] = lock.packages[key];
    const at = spec.lastIndexOf("@");
    const name = spec.slice(0, at);
    const ver = spec.slice(at + 1);
    const component: Record<string, unknown> = {
      type: "library",
      "bom-ref": `pkg:npm/${name.replace("@", "%40")}@${ver}`,
      name,
      version: ver,
      purl: `pkg:npm/${name.replace("@", "%40")}@${ver}`,
    };
    // "sha512-<base64>" as CycloneDX wants it: hex.
    const m = /^(sha\d+)-(.+)$/.exec(integrity ?? "");
    if (m) {
      const alg = { sha512: "SHA-512", sha384: "SHA-384", sha256: "SHA-256", sha1: "SHA-1" }[m[1]];
      if (alg) component.hashes = [{ alg, content: Buffer.from(m[2], "base64").toString("hex") }];
    }
    return component;
  })
  .sort((a, b) => String(a["bom-ref"]).localeCompare(String(b["bom-ref"])));

console.log(
  JSON.stringify(
    {
      bomFormat: "CycloneDX",
      specVersion: "1.5",
      version: 1,
      metadata: {
        timestamp: new Date().toISOString(),
        component: { type: "application", name: "hermetic-app (JavaScript packages)", version },
      },
      components,
    },
    null,
    2,
  ),
);
