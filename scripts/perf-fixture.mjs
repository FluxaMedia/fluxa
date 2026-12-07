import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const [out, libraryCount = "10000", continueCount = "20000", rails = "40"] = process.argv.slice(2);
if (!out) {
  console.error("usage: perf-fixture.mjs out.json [library=10000] [continue=20000] [rails=40]");
  process.exit(1);
}

const seed = JSON.parse(readFileSync(join(root, "native/fixtures/native-ui-fixture.json"), "utf8"));

let state = 0x9e3779b9;
const rand = () => {
  state ^= state << 13;
  state ^= state >>> 17;
  state ^= state << 5;
  return (state >>> 0) / 4294967296;
};

const words = ["Storm", "Night", "Echo", "Crown", "Harbor", "Velvet", "Iron", "Signal", "Ember", "Orbit", "Hollow", "Atlas", "Drift", "Lantern", "Cipher", "Summit"];
const title = () => `${words[Math.floor(rand() * 16)]} ${words[Math.floor(rand() * 16)]} ${Math.floor(rand() * 900)}`;
const item = (prefix, i) => ({
  id: `${prefix}-${i}`,
  type: rand() < 0.5 ? "movie" : "series",
  name: title(),
  year: String(1980 + Math.floor(rand() * 46)),
});
const resume = (prefix, i) => ({
  ...item(prefix, i),
  lastEpisodeName: title(),
  resumeProgressPercent: Math.floor(rand() * 95) + 2,
});
const many = (count, make) => Array.from({ length: Number(count) }, (_, i) => make(i));

seed.home.continueWatching = many(continueCount, (i) => resume("cw", i));
seed.home.categories = many(rails, (r) => ({
  name: `Synthetic Rail ${r}`,
  items: many(200, (i) => item(`r${r}`, i)),
}));
seed.library.watchlist = many(libraryCount, (i) => item("wl", i));
seed.library.continueWatching = many(continueCount, (i) => resume("lcw", i));
seed.library.completed = many(Math.floor(Number(libraryCount) / 2), (i) => item("done", i));
seed.library.liked = many(Math.floor(Number(libraryCount) / 4), (i) => item("liked", i));
seed.discover.results = many(5000, (i) => item("dc", i));

writeFileSync(out, JSON.stringify(seed));
