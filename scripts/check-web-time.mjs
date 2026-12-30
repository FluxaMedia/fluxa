import fs from "node:fs";
import path from "node:path";

const roots = ["native/fluxa-host/src", "native/fluxa-effects/src"];

function walk(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (entry.name.endsWith(".rs")) out.push(full);
  }
  return out;
}

const files = roots.flatMap((root) => walk(path.join(process.cwd(), root)));
files.push(path.join(process.cwd(), "core/fluxa-core/src/player/engine/youtube_cipher.rs"));

const failures = [];
for (const file of files) {
  fs.readFileSync(file, "utf8").split("\n").forEach((line, index) => {
    if (/std::time::\{[^}]*\bInstant\b|std::time::Instant|std::time::SystemTime::now/.test(line))
      failures.push(`${path.relative(process.cwd(), file)}:${index + 1}: std clocks panic in the browser, use web_time`);
  });
}
if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log("web builds use web_time clocks");
