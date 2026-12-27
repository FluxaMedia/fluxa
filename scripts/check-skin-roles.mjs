import path from "node:path";
import { readSheet } from "./skin-sheet.mjs";

const css = readSheet(path.join(process.cwd(), "shared", "skins", "default"));

const rules = [];
for (const m of css.matchAll(/([^{}@]+)\{([^{}]*)\}/g)) {
  const head = m[1].trim();
  if (head.startsWith(":root")) continue;
  for (const d of m[2].split(";")) {
    const k = d.indexOf(":");
    if (k < 0) continue;
    rules.push({ head, prop: d.slice(0, k).trim(), value: d.slice(k + 1).trim() });
  }
}

const parts = (value) => value.match(/calc\((?:[^()]|\([^()]*\))*\)|\S+/g) ?? [];
const every = (...allowed) => (value) => parts(value).every((part) => allowed.some((pattern) => pattern.test(part)));
const scaled = (token) => new RegExp(`^calc\\([\\d.]+px \\* var\\(--${token}\\)\\)$`);
const spacing = [/^0$/, /^var\(--page-padding\)$/, /^var\(--(space|step)-\d+\)$/, /^var\(--gap-(tight|snug|base|loose)\)$/, scaled("spacing")];
const checks = {
  gap: every(...spacing),
  padding: every(...spacing, /^gutter(-start)?$/),
  "padding-top": every(...spacing),
  "padding-bottom": every(...spacing),
  "border-radius": every(/^0$/, /^var\(--(radius-(sm|md|lg|pill|sheet)|(card|button|dialog)-radius)\)$/, /^calc\(var\(--((card|button|dialog)-)?radius\) \* [\d.]+\)$/),
  "font-size": every(/^var\(--text-(xs|sm|md|lg|xl)\)$/, /^calc\(var\(--text-(xs|sm|md|lg|xl)\) \* [\d.]+\)$/, scaled("text-scale"), /^(synopsis-size|card-title|card-subtitle)$/),
};

const bad = rules.filter((r) => checks[r.prop] && !checks[r.prop](r.value));
if (bad.length) {
  console.error(`${bad.length} values outside the skin scale (use --gap-*, --space-N, --step-N, --radius-*, --text-*, or calc(Npx * var(--spacing | --text-scale))):`);
  for (const r of bad.slice(0, 40)) console.error(`  ${r.head} { ${r.prop}: ${r.value} }`);
  process.exit(1);
}
console.log("skin spacing, radius and text sizes use the shared scale");
