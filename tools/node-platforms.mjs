// The platforms with a prebuilt native module of `@arqlet/node` (ADR 0030, section 3): the key of the package
// `@arqlet/node-<key>`, its `os`, `cpu` and `libc` fields, the Rust target, the runner of `platforms.yml` that builds it
// and the file cargo writes. `packages/node-<key>/package.json` are generated from this table
// (`node tools/node-platforms.mjs --write`, `--check` in CI and in the release check).
import {mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

export const NODE_PLATFORMS = [
  {key: 'darwin-arm64', os: 'darwin', cpu: 'arm64', target: 'aarch64-apple-darwin', runner: 'macos-latest', library: 'libarqlet_node.dylib', label: 'macOS on Apple silicon'},
  {key: 'linux-x64-gnu', os: 'linux', cpu: 'x64', libc: 'glibc', target: 'x86_64-unknown-linux-gnu', runner: 'ubuntu-latest', library: 'libarqlet_node.so', label: 'Linux x64 (glibc)'},
  {key: 'linux-arm64-gnu', os: 'linux', cpu: 'arm64', libc: 'glibc', target: 'aarch64-unknown-linux-gnu', runner: 'ubuntu-24.04-arm', library: 'libarqlet_node.so', label: 'Linux arm64 (glibc)'},
  {key: 'win32-x64-msvc', os: 'win32', cpu: 'x64', target: 'x86_64-pc-windows-msvc', runner: 'windows-latest', library: 'arqlet_node.dll', label: 'Windows x64 (MSVC)'},
];

const root = resolve(import.meta.dirname, '..');

/** The `package.json` of the platform package, for `version` (the workspace's). */
export function platformManifest(p, version) {
  return {
    name: `@arqlet/node-${p.key}`,
    version,
    description: `The native module of @arqlet/node for ${p.label}. Install @arqlet/node, not this package. Provisional.`,
    keywords: ['graph', 'layout', 'node-api', 'napi'],
    license: '(MIT OR Apache-2.0)',
    author: 'Benjamin Becker',
    homepage: 'https://github.com/intentweave/arqlet#readme',
    repository: {type: 'git', url: 'git+https://github.com/intentweave/arqlet.git', directory: `packages/node-${p.key}`},
    bugs: {url: 'https://github.com/intentweave/arqlet/issues'},
    os: [p.os],
    cpu: [p.cpu],
    ...(p.libc ? {libc: [p.libc]} : {}),
    files: ['arqlet.node', 'README.md', 'LICENSE-APACHE', 'LICENSE-MIT', 'CHANGELOG.md', 'THIRD_PARTY_NOTICES.md'],
    publishConfig: {access: 'public'},
    scripts: {prepack: 'node ../../tools/npm-prepack.mjs --node-module'},
  };
}

export function platformReadme(p) {
  return `# @arqlet/node-${p.key}

The native module of [\`@arqlet/node\`](https://www.npmjs.com/package/@arqlet/node) for ${p.label}, built with the
cargo feature \`query\`. It is installed by \`@arqlet/node\` as an optional dependency; install that package, not this
one. Provisional (ADR 0030).

License: MIT OR Apache-2.0. The licenses of the crates linked into the module are in \`THIRD_PARTY_NOTICES.md\`.
`;
}

const text = (o) => JSON.stringify(o, null, 2) + '\n';

/** Files `[path, content]` the repository keeps for every platform package. */
export function platformFiles(version) {
  return NODE_PLATFORMS.flatMap(p => [
    [`packages/node-${p.key}/package.json`, text(platformManifest(p, version))],
    [`packages/node-${p.key}/README.md`, platformReadme(p)],
  ]);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const version = JSON.parse(readFileSync(join(root, 'packages/node/package.json'), 'utf8')).version;
  const write = process.argv.includes('--write');
  let bad = 0;
  for (const [path, content] of platformFiles(version)) {
    let have = null;
    try { have = readFileSync(join(root, path), 'utf8'); } catch { /* missing */ }
    if (have === content) continue;
    if (write) { mkdirSync(join(root, path, '..'), {recursive: true}); writeFileSync(join(root, path), content); console.log(`wrote ${path}`); }
    else { console.error(`${path} is out of date (node tools/node-platforms.mjs --write)`); bad = 1; }
  }
  process.exit(bad);
}
