// A directory as the version store of a writer (#252, example, provisional). A version is written beside its place and
// renamed there, so a reader never sees a part of one: it is there with every view and its source graph, or not at all.
import {mkdir, readdir, readFile, rename, rm, writeFile} from 'node:fs/promises';
import {join} from 'node:path';

export function directoryStore(root) {
  const save = async (version, {source}) => {
    const next = join(root, `.next-${version.revision}`);
    await rm(next, {recursive: true, force: true});
    await mkdir(next, {recursive: true});
    await writeFile(join(next, 'version.json'), JSON.stringify(version));
    // The graph once per version, for a writer that restarts here. A large source would keep it less often.
    await writeFile(join(next, 'source.json'), JSON.stringify(await source()));
    await rename(next, join(root, String(version.revision)));
  };
  const read = async (revision, file) => JSON.parse(await readFile(join(root, String(revision), file), 'utf8'));
  return Object.assign(save, {
    version: revision => read(revision, 'version.json'),
    source: revision => read(revision, 'source.json'),
    /** The newest complete version's revision (numbered revisions). */
    latest: async () => Math.max(...(await readdir(root)).filter(n => !n.startsWith('.')).map(Number)),
  });
}
