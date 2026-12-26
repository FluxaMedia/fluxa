import fs from "node:fs";
import path from "node:path";

export function readSheets(skinRoot) {
  const { theme } = JSON.parse(fs.readFileSync(path.join(skinRoot, "manifest.json"), "utf8"));
  return [theme ?? []].flat().map((file) => ({
    file,
    css: fs.readFileSync(path.join(skinRoot, file), "utf8").replace(/\/\*[\s\S]*?\*\//g, (match) => match.replace(/[^\n]/g, " ")),
  }));
}

export function readSheet(skinRoot) {
  return readSheets(skinRoot).map((sheet) => sheet.css).join("\n");
}
