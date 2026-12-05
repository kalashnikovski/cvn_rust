// Writes down what the built screen was built from.
//
// `npm run build` runs this after Vite. It notes the SHA-256 of every file
// the screen is built from and of every file Vite wrote into `dist`, in
// `built_from.json`. A test of the program (`src-tauri/src/wiring.rs`) works
// the same sums out again, so a screen changed without being built again,
// or a built screen changed by hand, fails `cargo test`: `cargo build` packs
// whatever `dist` holds and builds no screen itself.
//
// A file's line ends are made the same before its sum is taken, since git
// may write them either way on another machine.
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const here = import.meta.dirname;

function under(folder) {
  return readdirSync(join(here, folder), { withFileTypes: true })
    .flatMap((entry) => {
      const path = `${folder}/${entry.name}`;
      return entry.isDirectory() ? under(path) : [path];
    });
}

const files = [
  'index.html',
  'package.json',
  'package-lock.json',
  'vite.config.js',
  ...under('src'),
  ...under('dist'),
].sort();

const sums = {};
for (const file of files) {
  const text = readFileSync(join(here, file), 'latin1').replaceAll('\r\n', '\n');
  sums[file] = createHash('sha256').update(text, 'latin1').digest('hex');
}
writeFileSync(join(here, 'built_from.json'), `${JSON.stringify(sums, null, 2)}\n`);
console.log(`built_from.json: ${files.length} files noted`);
