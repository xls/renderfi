// What is big in a web build: the code of each crate and the data, read
// from the .wasm file itself. Node or Deno.
//
//   RF_WEB_PROFILE=release scripts/build_web.sh showcase
//   node web/tests/size.mjs out/web/showcase/app.wasm [how many functions]
//
// Build with the `release` profile for this: the `web` profile strips the
// function names, and then only the totals can be told. (The numbers of a
// release build are larger than the web profile's, but the shares are
// about the same.)

import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const [path, top = "25"] = process.argv.slice(2);
if (!path) {
  console.error("usage: size.mjs <app.wasm> [how many functions]");
  process.exit(2);
}
const bytes = readFileSync(path);
let at = 8; // after the magic and the version
const leb = () => {
  let value = 0;
  let shift = 0;
  for (;;) {
    const b = bytes[at++];
    value += (b & 0x7f) * 2 ** shift;
    shift += 7;
    if (!(b & 0x80)) return value;
  }
};
const text = () => {
  const n = leb();
  const s = new TextDecoder().decode(bytes.subarray(at, at + n));
  at += n;
  return s;
};

const sections = {};
let imported = 0;
const bodies = []; // the size of each function's code
const names = new Map();
while (at < bytes.length) {
  const id = bytes[at++];
  const size = leb();
  const end = at + size;
  if (id === 2) {
    // imports: count the functions (they come first in the function numbers)
    for (let n = leb(); n > 0; n--) {
      text();
      text();
      const kind = bytes[at++];
      if (kind === 0) {
        leb();
        imported++;
      } else if (kind === 1) {
        at++;
        const flags = leb();
        leb();
        if (flags & 1) leb();
      } else if (kind === 2) {
        const flags = leb();
        leb();
        if (flags & 1) leb();
      } else {
        at += 2;
      }
    }
    sections.imports = size;
  } else if (id === 10) {
    for (let n = leb(); n > 0; n--) {
      const body = leb();
      bodies.push(body);
      at += body;
    }
    sections.code = size;
  } else if (id === 11) {
    sections.data = size;
  } else if (id === 0) {
    const name = text();
    if (name === "name") {
      while (at < end) {
        const sub = bytes[at++];
        const subEnd = leb() + at;
        if (sub === 1) {
          for (let n = leb(); n > 0; n--) {
            const index = leb();
            names.set(index, text());
          }
        }
        at = subEnd;
      }
    }
    sections[`custom ${name}`] = size;
  } else {
    sections[`section ${id}`] = (sections[`section ${id}`] ?? 0) + size;
  }
  at = end;
}

const kb = (n) => `${(n / 1024).toFixed(0).padStart(7)} KiB`;
console.log(`${path}: ${kb(bytes.length)}, ${kb(gzipSync(bytes, { level: 9 }).length)} gzipped`);
for (const [name, size] of Object.entries(sections).sort((a, b) => b[1] - a[1])) {
  if (size > 1024) console.log(`${kb(size)}  ${name}`);
}
if (!names.size) {
  console.log("no function names in the file (a stripped build): build with RF_WEB_PROFILE=release for the shares");
  process.exit(0);
}

/**
 * The crate a function is from. Rust's symbols (the "v0" form, `_R...`)
 * name the crate first: `C`, a hash (`s..._`), then the length and the name.
 */
const crate = (name) => {
  const m = /^_R.*?Cs[0-9A-Za-z]+_(\d+)_?/.exec(name);
  if (!m) return "(other)";
  return name.substr(m[0].length, Number(m[1]));
};
const perCrate = new Map();
const functions = bodies.map((size, i) => ({ size, name: names.get(imported + i) ?? `function ${imported + i}` }));
for (const f of functions) perCrate.set(crate(f.name), (perCrate.get(crate(f.name)) ?? 0) + f.size);
console.log("\ncode by crate:");
for (const [name, size] of [...perCrate].sort((a, b) => b[1] - a[1]).slice(0, 30)) console.log(`${kb(size)}  ${name}`);
console.log(`\nthe ${top} largest functions:`);
for (const f of functions.sort((a, b) => b.size - a.size).slice(0, Number(top))) console.log(`${kb(f.size)}  ${f.name.slice(0, 110)}`);
