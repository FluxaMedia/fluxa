import { openExternal } from "./external.js";
import { mountAccessibility } from "./a11y.js";
import { mountArtwork, place } from "./artwork.js";
import init, { FluxaWeb } from "./pkg/fluxa_web.js";
import { createCrashReporter } from "./crash.js";
import { createPlayer } from "./player.js";
import { createTrailer } from "./trailer.js";
import { installRemote } from "./remote.js";

const formFactor = /smart-tv|smarttv/i.test(navigator.userAgent)
  ? "tv"
  : matchMedia("(hover: none) and (pointer: coarse)").matches ? "mobile" : "desktop";
const FONTS = [
  ...["arabic", "hebrew"].flatMap((script) =>
    ["regular", "medium", "bold"].map((weight) => `noto_sans_${script}_${weight}`)),
  "noto_sans_math_regular",
  "twemoji_colr",
];
const query = new URLSearchParams(location.search);
const crash = createCrashReporter();

const page = document.documentElement;
const fullscreenElement = () => document.fullscreenElement ?? document.webkitFullscreenElement;
const toggleFullscreen = () => {
  const toggle = fullscreenElement()
    ? (document.exitFullscreen ?? document.webkitExitFullscreen).call(document)
    : (page.requestFullscreen ?? page.webkitRequestFullscreen).call(page);
  toggle
    ?.then(() => formFactor === "mobile" && fullscreenElement() && screen.orientation?.lock?.("landscape"))
    .catch(() => {});
};

const setFavicon = (source) => {
  const holder = document.createElement("div");
  holder.style.cssText = "position:absolute;visibility:hidden";
  holder.innerHTML = source;
  document.body.append(holder);
  const svg = holder.querySelector("svg");
  const { x, y, width, height } = svg.getBBox();
  const side = Math.max(width, height);
  svg.setAttribute("viewBox", `${x - (side - width) / 2} ${y - (side - height) / 2} ${side} ${side}`);
  const markup = new XMLSerializer().serializeToString(svg);
  holder.remove();
  document.querySelector("link[rel=icon]").href = `data:image/svg+xml,${encodeURIComponent(markup)}`;
};

const main = async () => {
  const proxy = query.get("proxy") ?? query.get("imageProxy");

  const webgpu = Boolean(navigator.gpu && (await navigator.gpu.requestAdapter().catch(() => null)));

  setFavicon(await (await fetch("favicon.svg")).text());

  await init();
  const app = new FluxaWeb("fluxa", formFactor, "web", webgpu, proxy);
  app.set_fullscreen_available(Boolean(document.fullscreenEnabled ?? document.webkitFullscreenEnabled));
  const syncAccessibility = mountAccessibility(app, document.getElementById("fluxa"), document.getElementById("a11y"));
  for (const name of FONTS) {
    fetch(`fonts/${name}.ttf`)
      .then((response) => (response.ok ? response.arrayBuffer() : null))
      .then((font) => font && app.add_font(new Uint8Array(font)))
      .catch(() => {});
  }
  const canvas = document.getElementById("fluxa");
  const artwork = document.getElementById("artwork");
  const trailer = createTrailer({ app, layer: artwork, place });
  const syncArtwork = mountArtwork(app, artwork, document.getElementById("artwork-top"), trailer);
  const safeArea = getComputedStyle(document.getElementById("safe-area"));
  const fit = () => {
    app.set_safe_insets(parseFloat(safeArea.paddingTop) || 0, parseFloat(safeArea.paddingBottom) || 0);
    app.resize();
  };
  fit();
  addEventListener("resize", fit);
  const player = createPlayer({ app, video: document.getElementById("video"), proxy, trailer });
  installRemote(app, () => app.back());

  const actionHandlers = [];
  window.fluxaOnAction = (handler) => actionHandlers.push(handler);

  let accessAt = 0;
  let watching = false;
  const tick = (now) => {
    if (now - accessAt > 250) {
      accessAt = now;
      syncAccessibility();
    }
    crash.setEnabled(app.crash_reports_enabled());
    player.poll();
    app.set_window_fullscreen(Boolean(fullscreenElement()));
    const actions = app.frame();
    const playing = app.player_open();
    const left = watching && !playing && formFactor === "mobile" && fullscreenElement();
    watching = playing;
    if (app.take_fullscreen_toggle() || left) toggleFullscreen();
    syncArtwork();
    const cursor = app.cursor();
    if (canvas.style.cursor !== cursor) canvas.style.cursor = cursor;
    if (actions) {
      for (const action of JSON.parse(actions)) {
        for (const handler of actionHandlers) handler(action);
      }
    }
    const external = app.take_external_play();
    if (external) openExternal(JSON.parse(external));
    const sound = app.take_launch_sound();
    if (sound) {
      const url = URL.createObjectURL(new Blob([sound], { type: "audio/mp4" }));
      new Audio(url).play().catch(() => {});
    }
    const iconSvg = app.take_app_icon_svg();
    if (iconSvg) {
      setFavicon(iconSvg);
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
};

main();
