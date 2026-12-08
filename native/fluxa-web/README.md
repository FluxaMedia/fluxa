# fluxa-web

The renderer compiled to wasm for the browser. `www/` is the static shell.

```bash
scripts/build-web.sh dist-web/site      # static site, ready for GitHub Pages
```

Pushes to master that touch `native`, `core` or `shared` deploy the site through `.github/workflows/pages.yml`.

Query parameters:

- `proxy=<base url>` routes artwork, HLS manifests and subtitles through a server exposing `/proxy?url=`.

Playback uses the page's `<video>` element behind the transparent canvas. HLS goes through the browser pipeline when it can and through hls.js otherwise.
