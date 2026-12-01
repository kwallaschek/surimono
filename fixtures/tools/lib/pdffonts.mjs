// Which fonts a print used, against the fixture fonts (fixtures/fonts/).
//
// A print made for a reference may use no system font: "same input, same output" (CLAUDE.md)
// fails silently otherwise, as it did in Q-CF-07. Three neutrality pages had a <pre> whose
// UA default `font-family: monospace` the page never overrode; Chromium printed it in the
// fleet machine's DejaVu Sans Mono and Noto Sans CJK JP, and GitHub's runner, with other
// system fonts, printed it differently. Every font embedded in a PDF Chromium writes is
// listed by poppler's pdffonts under its PostScript name, with a six-letter subset tag; a
// name that isn't one of the fixture fonts' PostScript names is a font the machine chose.

import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { FIXTURES_DIR } from "./fixtures.mjs";

/**
 * The PostScript name (name ID 6) of an OpenType or TrueType font file's bytes, or null
 * when it has none. Reads the sfnt table directory and the `name` table only.
 */
export function postScriptName(buf) {
  if (buf.length < 12) return null;
  const tables = buf.readUInt16BE(4);
  let name = null;
  for (let i = 0; i < tables; i++) {
    const rec = 12 + i * 16;
    if (rec + 16 > buf.length) return null;
    if (buf.toString("latin1", rec, rec + 4) === "name") name = buf.readUInt32BE(rec + 8);
  }
  if (name === null || name + 6 > buf.length) return null;
  const count = buf.readUInt16BE(name + 2);
  const strings = name + buf.readUInt16BE(name + 4);
  let mac = null;
  for (let i = 0; i < count; i++) {
    const r = name + 6 + i * 12;
    if (r + 12 > buf.length) break;
    const [platform, , , id, length, offset] = [0, 2, 4, 6, 8, 10].map((o) => buf.readUInt16BE(r + o));
    if (id !== 6) continue;
    const start = strings + offset;
    if (start + length > buf.length) continue;
    const bytes = buf.subarray(start, start + length);
    // Windows (3) and Unicode (0) names are UTF-16BE; Macintosh (1) Roman is ASCII for a PostScript name.
    if (platform === 3 || platform === 0) return Buffer.from(bytes).swap16().toString("utf16le");
    if (platform === 1 && mac === null) mac = bytes.toString("latin1");
  }
  return mac;
}

/** The PostScript names of the fixture fonts (every .ttf and .otf in `dir`), sorted. */
export function fixtureFontNames(dir = path.join(FIXTURES_DIR, "fonts")) {
  const names = fs
    .readdirSync(dir)
    .filter((f) => /\.(ttf|otf)$/i.test(f))
    .map((f) => {
      const n = postScriptName(fs.readFileSync(path.join(dir, f)));
      if (!n) throw new Error(`${path.join(dir, f)}: no PostScript name`);
      return n;
    });
  return [...new Set(names)].sort();
}

/**
 * The font names in pdffonts' output, without the subset tag ("ABCDEF+"), each once, in
 * order. The name is the first column, which pdffonts pads to the width of its header rule.
 */
export function parsePdffonts(out) {
  const lines = out.split("\n");
  const rule = lines.findIndex((l) => /^-+ /.test(l));
  if (rule < 0) return [];
  const width = lines[rule].indexOf(" ");
  const names = lines
    .slice(rule + 1)
    .filter((l) => l.trim())
    .map((l) => l.slice(0, width).trim().replace(/^[A-Z]{6}\+/, ""));
  return [...new Set(names)];
}

/** The fonts embedded in a PDF (pdffonts), as parsePdffonts gives them. */
export function pdfFonts(pdf) {
  return parsePdffonts(execFileSync("pdffonts", [pdf], { encoding: "utf8" }));
}

/** The names among `used` that aren't fixture fonts: fonts the machine chose. */
export function foreignFonts(used, fixture) {
  const ok = new Set(fixture);
  return used.filter((n) => !ok.has(n));
}
