const MAX_PIXELS = 2560 * 1440;

const HEADER = /^\s*\[(script info|v4\+? styles)\]/im;

export const isAss = (text) => HEADER.test(text);

const seconds = (stamp) => stamp.split(":").reduce((total, part) => total * 60 + Number(part), 0);

const vttTime = (time) => {
  const whole = Math.floor(time);
  const pad = (value, length = 2) => String(value).padStart(length, "0");
  const milliseconds = Math.min(999, Math.round((time - whole) * 1000));
  return `${pad(Math.floor(whole / 3600))}:${pad(Math.floor(whole / 60) % 60)}:${pad(whole % 60)}.${pad(milliseconds, 3)}`;
};

export const assLine = (spoken) =>
  /\\p[1-9]/.test(spoken)
    ? ""
    : spoken
        .replace(/\{[^}]*\}/g, "")
        .replace(/\\[Nn]/g, "\n")
        .replace(/\\h/g, " ")
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/\n\s*\n/g, "\n")
        .trim();

export const assFormat = (script) => {
  const events = script.slice(script.indexOf("[Events]"));
  return (/^Format:(.*)$/m.exec(events)?.[1] ?? "Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text")
    .split(",")
    .map((field) => field.trim());
};

export const assToVtt = (text) => {
  const events = text.slice(Math.max(0, text.search(/^\[events\]/im)));
  const format = /^Format:(.*)$/im.exec(events)?.[1].split(",").map((name) => name.trim().toLowerCase());
  if (!format) return "WEBVTT\n\n";
  const [start, end, line] = ["start", "end", "text"].map((name) => format.indexOf(name));
  const cues = [...events.matchAll(/^Dialogue:(.*)$/gim)].flatMap(([, body]) => {
    const fields = body.split(",");
    const plain = assLine(fields.slice(line).join(","));
    const [from, to] = [seconds(fields[start]), seconds(fields[end])];
    return plain && to > from ? [`${vttTime(from)} --> ${vttTime(to)}\n${plain}`] : [];
  });
  return `WEBVTT\n\n${cues.join("\n\n")}\n`;
};

const layout = (video, fit) => {
  const { clientWidth, clientHeight, videoWidth, videoHeight } = video;
  const ratio = Math.min(devicePixelRatio, Math.sqrt(MAX_PIXELS / (clientWidth * clientHeight)));
  const width = Math.round(clientWidth * ratio);
  const height = Math.round(clientHeight * ratio);
  const size = { width, height, videoWidth, videoHeight, top: 0, bottom: 0, left: 0, right: 0 };
  if (fit === "stretch") return size;
  const pick = fit === "fill" ? Math.max : Math.min;
  const zoom = pick(width / videoWidth, height / videoHeight);
  size.left = size.right = Math.round((width - videoWidth * zoom) / 2);
  size.top = size.bottom = Math.round((height - videoHeight * zoom) / 2);
  return size;
};

export const createAss = ({ video, onFail }) => {
  let worker = null;
  let canvas = null;
  let failed = false;
  let script = null;
  let attached = 0;
  let fit = "fit";
  let toScriptTime = (time) => time;
  let sent = "";
  let busy = false;
  let stale = false;
  let watching = 0;

  const fail = (reason) => {
    console.warn(`[fluxa] ASS renderer failed: ${reason}`);
    failed = true;
    hide();
    worker?.terminate();
    canvas?.remove();
    onFail();
  };

  const start = () => {
    if (worker || failed) return;
    try {
      canvas = document.createElement("canvas");
      canvas.style.pointerEvents = "none";
      const target = canvas.transferControlToOffscreen();
      const { search } = new URL(import.meta.url);
      worker = new Worker(new URL(`./ass_worker.js${search}`, import.meta.url), { type: "module" });
      worker.onerror = (event) => fail(event.message || "worker did not load");
      worker.onmessage = ({ data }) => {
        if (data.error) return fail(data.error);
        busy = false;
        if (stale) draw();
      };
      video.after(canvas);
      busy = true;
      worker.postMessage({ canvas: target }, [target]);
    } catch (error) {
      fail(error);
    }
  };

  const draw = () => {
    if (script === null || !video.videoWidth || !video.clientWidth) return;
    stale = busy;
    if (busy) return;
    const size = layout(video, fit);
    const key = JSON.stringify(size);
    const message = { time: toScriptTime(video.currentTime) };
    if (key !== sent) message.size = size;
    sent = key;
    busy = true;
    worker.postMessage(message);
  };

  const watch = (run) => {
    if (run !== watching) return;
    draw();
    if (video.requestVideoFrameCallback) video.requestVideoFrameCallback(() => watch(run));
    else requestAnimationFrame(() => watch(run));
  };

  const hide = () => {
    script = null;
    stale = false;
    watching++;
    if (canvas) canvas.style.display = "none";
  };

  addEventListener("resize", draw);
  for (const name of ["seeked", "loadeddata"]) video.addEventListener(name, draw);

  return {
    hide,
    draw,
    show(text) {
      start();
      if (failed) return false;
      if (script === text) return true;
      script = text;
      attached = text.fonts?.length ?? 0;
      canvas.style.display = "block";
      worker.postMessage(
        typeof text === "string" ? { script: text } : { header: text.header, fonts: text.fonts, events: text.events },
      );
      busy = true;
      stale = true;
      watch(++watching);
      return true;
    },
    feed(stream, event) {
      if (script !== stream) return;
      if (stream.fonts.length !== attached) {
        script = null;
        return void this.show(stream);
      }
      worker.postMessage({ line: event });
      stale = true;
    },
    setFit(mode) {
      fit = mode;
      draw();
    },
    retime(delay, speed) {
      toScriptTime = (time) => (time - delay) / speed;
      draw();
    },
  };
};
