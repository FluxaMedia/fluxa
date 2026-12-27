import createBetterass from "./pkg/betterass.js";

const FONTS = ["manrope", "noto_sans_arabic", "noto_sans_hebrew"].flatMap((family) =>
  ["regular", "bold"].map((weight) => `${family}_${weight}.ttf`));

let stage = null;
let canvas = null;
let context = null;
let resized = false;

const open = async (target) => {
  canvas = target;
  context = canvas.getContext("2d");
  const { search } = new URL(import.meta.url);
  const [module, fonts] = await Promise.all([
    createBetterass({ locateFile: (name) => new URL(`./pkg/${name}${search}`, import.meta.url).href }),
    Promise.all(FONTS.map(async (name) => {
      const response = await fetch(new URL(`./fonts/${name}`, import.meta.url));
      return response.ok ? new Uint8Array(await response.arrayBuffer()) : null;
    })),
  ]);
  module.FS.mkdir("/fonts");
  FONTS.forEach((name, index) => fonts[index] && module.FS.writeFile(`/fonts/${name}`, fonts[index]));
  if (!module._stage_open()) throw new Error("betterass did not start");
  stage = module;
};

const load = (script) => {
  const bytes = new TextEncoder().encode(script);
  const pointer = stage._malloc(bytes.length + 1);
  stage.HEAPU8.set(bytes, pointer);
  stage.HEAPU8[pointer + bytes.length] = 0;
  const loaded = stage._stage_load(pointer, bytes.length);
  stage._free(pointer);
  if (!loaded) throw new Error("not an ASS script");
  context.clearRect(0, 0, canvas.width, canvas.height);
  resized = true;
};

const resize = ({ width, height, videoWidth, videoHeight, top, bottom, left, right }) => {
  canvas.width = width;
  canvas.height = height;
  stage._stage_resize(width, height, videoWidth, videoHeight, top, bottom, left, right);
  resized = true;
};

const draw = (time) => {
  const pointer = stage._stage_draw(time * 1000, resized ? 1 : 0);
  resized = false;
  if (!pointer) return;
  const [x, y, width, height, pixels] = stage.HEAP32.subarray(pointer >> 2, (pointer >> 2) + 5);
  context.clearRect(0, 0, canvas.width, canvas.height);
  if (!width || !height) return;
  const start = pixels >>> 0;
  const area = new Uint8ClampedArray(stage.HEAPU8.buffer, start, width * height * 4);
  context.putImageData(new ImageData(area, width, height), x, y);
};

const handle = async ({ canvas: target, script, size, time }) => {
  if (target) await open(target);
  if (script !== undefined) load(script);
  if (size) resize(size);
  if (time !== undefined) draw(time);
};

let queue = Promise.resolve();
self.onmessage = ({ data }) => {
  queue = queue
    .then(() => handle(data))
    .then(() => self.postMessage({ done: true }))
    .catch((error) => self.postMessage({ error: String(error) }));
};
