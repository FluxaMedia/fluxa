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
const query = new URLSearchParams(location.search);
const crash = createCrashReporter();

const main = async () => {
  const proxy = query.get("proxy") ?? query.get("imageProxy");

  const webgpu = Boolean(navigator.gpu && (await navigator.gpu.requestAdapter().catch(() => null)));

  await init();
  const app = new FluxaWeb("fluxa", formFactor, "web", webgpu, proxy);
  const syncAccessibility = mountAccessibility(app, document.getElementById("fluxa"), document.getElementById("a11y"));
  const artwork = document.getElementById("artwork");
  const trailer = createTrailer({ app, layer: artwork, place });
  const syncArtwork = mountArtwork(app, artwork, document.getElementById("artwork-top"), trailer);
  addEventListener("resize", () => app.resize());
  const player = createPlayer({ app, video: document.getElementById("video"), proxy, trailer });
  installRemote(app, () => app.back());

  const actionHandlers = [];
  window.fluxaOnAction = (handler) => actionHandlers.push(handler);

  let accessAt = 0;
  const tick = (now) => {
    if (now - accessAt > 250) {
      accessAt = now;
      syncAccessibility();
    }
    crash.setEnabled(app.crash_reports_enabled());
    player.poll();
    const actions = app.frame();
    syncArtwork();
    if (actions) {
      for (const action of JSON.parse(actions)) {
        for (const handler of actionHandlers) handler(action);
      }
    }
    const sound = app.take_launch_sound();
    if (sound) {
      const url = URL.createObjectURL(new Blob([sound], { type: "audio/mp4" }));
      new Audio(url).play().catch(() => {});
    }
    const iconSvg = app.take_app_icon_svg();
    if (iconSvg) {
      document.querySelector("link[rel=icon]").href = `data:image/svg+xml,${encodeURIComponent(iconSvg)}`;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
};

main();
