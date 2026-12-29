import { readFileSync } from "node:fs";

const APPEARANCE = /(?:^|[{;\s])(background|color|border-color|border|box-shadow|backdrop-filter|border-radius|transition|animation)\s*:/g;
const BUDGET = { "phone.css": 16, "tv.css": 73 };

let failed = false;
for (const [file, budget] of Object.entries(BUDGET)) {
  const sheet = readFileSync(new URL(`../shared/skins/default/styles/${file}`, import.meta.url), "utf8");
  const found = sheet.match(APPEARANCE)?.length ?? 0;
  if (found > budget) {
    console.error(`${file}: ${found} appearance declarations, ${budget} allowed. Put looks in the shared sheets.`);
    failed = true;
  } else if (found < budget) {
    console.error(`${file}: ${found} appearance declarations, lower its budget from ${budget} to ${found}.`);
    failed = true;
  }
}
if (failed) process.exit(1);
console.log("platform sheets add no new appearance rules");
