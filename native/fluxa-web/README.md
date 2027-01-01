# fluxa-web

The renderer compiled to wasm for the browser. `www/` is the static shell.

```bash
scripts/build-web.sh dist-web/site      # static site, ready for GitHub Pages
```

The build needs Emscripten (`emcc` on `PATH`) for the ASS renderer.

Pushes to master that touch `native`, `core` or `shared` deploy the site through `.github/workflows/pages.yml`.

Query parameters:

- `proxy=<base url>` routes artwork, HLS manifests and subtitles through a server exposing `/proxy?url=`.

Playback uses the page's `<video>` element behind the transparent canvas. HLS goes through the browser pipeline when it can and through hls.js otherwise.

When `<video>` cannot play a file as it is and the host allows Range requests from other origins, `www/engine.js` remuxes it into fragmented MP4 for Media Source Extensions. Video is copied. Audio the browser cannot decode (AC-3, E-AC-3, DTS, TrueHD) is decoded in WebAssembly and encoded to FLAC. Video the browser cannot decode is not converted. The libraries come from `package.json` and are copied into `vendor/` by the build.

An MKV the browser can play stays in `<video>` until an embedded subtitle or another audio track is picked; the engine then takes over at the same position. `www/mkv.js` reads the ASS, SRT and PGS subtitles, and the attached fonts, from the bytes the engine already downloads, so lines appear as that part of the file is fetched. After a seek, lines that began earlier are found through the Matroska cue index. ASS is drawn by betterass, SRT by the browser and PGS by `www/pgs.js`.

ASS and SSA subtitles from addons are drawn by [betterass](https://github.com/KhooLy/betterass), compiled to wasm by `scripts/build-betterass-web.sh`. It runs on one thread in a worker (`www/ass_worker.js`) and draws on a canvas between the video and the UI. Text falls back to the fonts the site ships, so scripts without embedded CJK fonts miss those letters. If the renderer cannot start, the browser shows the same lines as plain text.

Subtitle sync reads the video a second time from the page, so it only works when the video host sends CORS headers.
