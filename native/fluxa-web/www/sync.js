const LISTEN_SPEED = 2;
const OPEN_TIMEOUT = 20000;
const LISTEN_TIMEOUT = 120000;
const CUES_TIMEOUT = 40000;
const CUES_SETTLED = 6000;
const POLL = 100;

const RECORDER = `
registerProcessor("recorder", class extends AudioWorkletProcessor {
  process([input]) {
    if (input[0]) this.port.postMessage(input[0].slice());
    return true;
  }
});`;

const sleep = (time) => new Promise((resolve) => setTimeout(resolve, time));

const once = (target, name, time) =>
  new Promise((resolve, reject) => {
    const late = setTimeout(() => reject(new Error(`${name} timed out`)), time);
    target.addEventListener(name, () => (clearTimeout(late), resolve()), { once: true });
    target.addEventListener("error", () => (clearTimeout(late), reject(new Error("media error"))), { once: true });
  });

export const createSync = ({ app, wrap, isHls, loadHls }) => {
  const open = new Set();

  const openSide = async (url, start) => {
    const media = document.createElement("video");
    media.crossOrigin = "anonymous";
    media.preload = "auto";
    media.playsInline = true;
    const side = { media, hls: null, closed: false };
    side.close = () => {
      side.closed = true;
      open.delete(side);
      side.hls?.destroy();
      media.removeAttribute("src");
      media.load();
    };
    open.add(side);
    try {
      const ready = once(media, "loadedmetadata", OPEN_TIMEOUT);
      ready.catch(() => {});
      if (isHls(url) && !media.canPlayType("application/vnd.apple.mpegurl")) {
        const Hls = await loadHls();
        side.hls = new Hls({ enableWorker: true, maxBufferLength: 120, startPosition: start });
        side.hls.loadSource(wrap(url));
        side.hls.attachMedia(media);
      } else {
        media.src = wrap(url);
      }
      await ready;
      if (Math.abs(media.currentTime - start) > 0.5) {
        const seeked = once(media, "seeked", OPEN_TIMEOUT);
        media.currentTime = start;
        await seeked;
      }
      return side;
    } catch (error) {
      side.close();
      throw error;
    }
  };

  const record = async ({ url, start, length, rate }) => {
    const side = await openSide(url, start);
    const { media } = side;
    let context = null;
    try {
      context = new AudioContext({ sampleRate: rate });
      const module = URL.createObjectURL(new Blob([RECORDER], { type: "text/javascript" }));
      await context.audioWorklet.addModule(module).finally(() => URL.revokeObjectURL(module));
      await context.resume();
      const recorder = new AudioWorkletNode(context, "recorder", {
        channelCount: 1,
        channelCountMode: "explicit",
      });
      context.createMediaElementSource(media).connect(recorder).connect(context.destination);

      const samples = new Int16Array(Math.ceil((length / LISTEN_SPEED) * rate));
      let filled = 0;
      let playing = false;
      media.addEventListener("waiting", () => (playing = false));
      media.addEventListener("playing", () => {
        filled = Math.max(0, Math.round(((media.currentTime - start) / LISTEN_SPEED) * rate));
        playing = true;
      });
      recorder.port.onmessage = ({ data }) => {
        if (!playing) return;
        for (const value of data) {
          if (filled >= samples.length) return;
          samples[filled++] = Math.max(-1, Math.min(1, value)) * 32767;
        }
      };

      media.preservesPitch = true;
      media.playbackRate = LISTEN_SPEED;
      await media.play();
      const deadline = performance.now() + LISTEN_TIMEOUT;
      while (filled < samples.length && !media.ended && !side.closed && performance.now() < deadline) {
        await sleep(POLL);
      }
      const heard = samples.subarray(0, filled);
      return heard.some((value) => value !== 0) ? heard : new Int16Array();
    } finally {
      side.close();
      context?.close();
    }
  };

  const captions = (media) =>
    [...media.textTracks].filter((track) => track.kind === "subtitles" || track.kind === "captions");

  const readCues = async ({ url, start, length }, wanted) => {
    const side = await openSide(url, start);
    try {
      const deadline = performance.now() + CUES_TIMEOUT;
      let track = null;
      let count = 0;
      let grewAt = performance.now();
      while (!side.closed && performance.now() < deadline) {
        if (!track) {
          const tracks = captions(side.media);
          track = tracks.find((item) => item.label === wanted.label && item.language === wanted.language);
          if (track) {
            for (const other of tracks) other.mode = other === track ? "hidden" : "disabled";
          }
        }
        const cues = [...(track?.cues ?? [])];
        if (cues.length > count) {
          count = cues.length;
          grewAt = performance.now();
        }
        if (cues.some((cue) => cue.startTime >= start + length)) break;
        if (count > 0 && performance.now() - grewAt > CUES_SETTLED) break;
        await sleep(POLL);
      }
      return [...(track?.cues ?? [])]
        .filter((cue) => cue.endTime > start && cue.startTime < start + length)
        .map((cue) => [cue.startTime, cue.endTime, cue.text]);
    } finally {
      side.close();
    }
  };

  return {
    async listen(request) {
      const samples = await record(request).catch(() => new Int16Array());
      app.video_heard(request.id, request.start, LISTEN_SPEED, samples);
    },
    async readSubtitle(request, wanted) {
      const lines = wanted ? await readCues(request, wanted).catch(() => []) : [];
      app.video_captions(request.id, JSON.stringify(lines));
    },
    stop() {
      for (const side of [...open]) side.close();
    },
  };
};
