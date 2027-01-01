// Writes app/bun.nix from app/bun.lock: every package the frontend
// installs, as a fetch that Nix can check (the tarball's address and its
// checksum). The Nix build of the desktop app installs from these, with
// no network. Run it after any change to bun.lock:
//
//   bun .github/scripts/bun-nix.ts app/bun.lock > app/bun.nix
//
// `nix flake check` fails if bun.nix is out of date. The format is the
// one bun2nix's fetchBunDeps reads (https://github.com/nix-community/bun2nix).

type Entry = [string, string?, unknown?, string?];

const lockPath = process.argv[2];
if (!lockPath) {
  console.error("usage: bun bun-nix.ts path/to/bun.lock > bun.nix");
  process.exit(2);
}
const lock = Bun.JSONC.parse(await Bun.file(lockPath).text()) as { packages: Record<string, Entry> };

const fetches = new Map<string, string>();
for (const [key, [spec, registry, , integrity]] of Object.entries(lock.packages)) {
  const at = spec.lastIndexOf("@");
  const name = spec.slice(0, at);
  const version = spec.slice(at + 1);
  if (!integrity?.startsWith("sha") || !/^\d/.test(version)) {
    console.error(`${key}: only packages from an npm registry are handled (got ${spec})`);
    process.exit(1);
  }
  const base = (registry || "https://registry.npmjs.org/").replace(/\/?$/, "/");
  const file = name.slice(name.lastIndexOf("/") + 1);
  fetches.set(
    spec,
    `  "${spec}" = fetchurl {\n    url = "${base}${name}/-/${file}-${version}.tgz";\n    hash = "${integrity}";\n  };`,
  );
}

const sorted = [...fetches.keys()].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
console.log(`# Made by .github/scripts/bun-nix.ts from bun.lock: don't edit it by hand.
#
# The packages the frontend installs, for bun2nix's fetchBunDeps.
{
  fetchurl,
  ...
}:
{
${sorted.map((k) => fetches.get(k)).join("\n")}
}`);
