import { mountArtwork } from "./artwork.js";
import init, { FluxaWeb } from "./pkg/fluxa_web.js";

const form = new URLSearchParams(location.search).get("form") ?? "desktop";
const tell = (message) => {
  if (parent !== window) parent.postMessage({ from: "fluxa-studio", ...message }, "*");
};

const withFullLinks = (json) => json.replace(/"studio\//g, `"${new URL("studio/", location.href)}`);

const main = async () => {
  const demo = JSON.parse(withFullLinks(await (await fetch("studio/demo.json")).text()));
  const webgpu = Boolean(navigator.gpu && (await navigator.gpu.requestAdapter().catch(() => null)));
  await init();
  const app = FluxaWeb.studio("fluxa", form, webgpu);
  const canvas = document.getElementById("fluxa");
  const syncArtwork = mountArtwork(app, document.getElementById("artwork"), document.getElementById("artwork-top"), { place() {} });

  const open = (route, detail) => {
    demo.navigation = { route, params: null };
    if (detail) demo.detail = { ...demo.detail, id: detail.id, contentType: detail.type, meta: { ...demo.detail.meta, ...detail } };
    app.show_snapshot(JSON.stringify(demo));
  };
  const itemById = (id) =>
    [demo.home.heroItems, demo.home.continueWatching, ...demo.home.categories.map((row) => row.items)].flat().find((item) => item.id === id);
  const follow = (action) => {
    if (action.type === "navigate") open(action.destination);
    if (action.type === "browse") open("discover");
    if (action.type === "back") open("home");
    if (action.type === "detail" || action.type === "detailModal") open("detail", itemById(action.id));
  };

  const requests = {
    skin: ({ files }) => ({ problems: JSON.parse(app.wear_skin(JSON.stringify(files))), tokens: JSON.parse(FluxaWeb.theme_tokens()) }),
    unpack: ({ css, beside }) => JSON.parse(FluxaWeb.unpack_skin(css, JSON.stringify(beside))),
    theme: ({ code }) => ({ values: JSON.parse(FluxaWeb.read_theme(code)) }),
    screen: ({ route }) => open(route),
  };
  addEventListener("message", ({ source, data }) => {
    const run = source === parent && Object.hasOwn(requests, data?.ask) && requests[data.ask];
    if (run) tell({ answer: data.id, ...run(data) });
  });
  addEventListener("resize", () => app.resize());

  const tick = () => {
    const actions = app.frame();
    syncArtwork();
    const cursor = app.cursor();
    if (canvas.style.cursor !== cursor) canvas.style.cursor = cursor;
    if (actions) JSON.parse(actions).forEach(follow);
    requestAnimationFrame(tick);
  };
  open("home");
  requestAnimationFrame(tick);
  tell({ ready: true, files: JSON.parse(FluxaWeb.default_skin()), tokens: JSON.parse(FluxaWeb.theme_tokens()) });
};

main().catch((error) => tell({ failed: String(error) }));
