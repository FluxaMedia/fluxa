const LONGEST = 60000;

const unpack = ({ rle, width, height }, palette) => {
  const image = new ImageData(width, height);
  const pixels = new Uint32Array(image.data.buffer);
  for (let at = 0, x = 0, y = 0; at < rle.length && y < height; ) {
    let color = rle[at++];
    let run = 1;
    if (!color) {
      const flags = rle[at++];
      if (!flags) {
        x = 0;
        y++;
        continue;
      }
      run = flags & 0x40 ? ((flags & 0x3f) << 8) | rle[at++] : flags & 0x3f;
      color = flags & 0x80 ? rle[at++] : 0;
    }
    if (x < width) pixels.fill(palette[color], y * width + x, y * width + Math.min(width, x + run));
    x += run;
  }
  return image;
};

export const createPgs = ({ video }) => {
  let canvas = null;
  let stream = null;
  let fit = "fit";
  let toStreamTime = (time) => time;
  let drawn = "";
  let watching = 0;

  const showing = (time) => {
    let low = 0;
    let high = stream.events.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (stream.events[middle].start <= time) low = middle + 1;
      else high = middle;
    }
    const event = stream.events[low - 1];
    return event && time - event.start < LONGEST ? event : null;
  };

  const place = ([planeWidth, planeHeight]) => {
    const { clientWidth, clientHeight, videoWidth, videoHeight } = video;
    let width = clientWidth;
    let height = clientHeight;
    if (fit !== "stretch") {
      const pick = fit === "fill" ? Math.max : Math.min;
      const scale = (pick(width / videoWidth, height / videoHeight) * videoWidth) / planeWidth;
      width = planeWidth * scale;
      height = planeHeight * scale;
    }
    Object.assign(canvas.style, {
      width: `${width}px`,
      height: `${height}px`,
      left: `${(clientWidth - width) / 2}px`,
      top: `${(clientHeight - height) / 2}px`,
    });
  };

  const draw = () => {
    if (!stream || !video.videoWidth || !video.clientWidth) return;
    const event = showing(toStreamTime(video.currentTime) * 1000);
    const key = event ? `${event.start} ${video.clientWidth} ${video.clientHeight} ${fit}` : "";
    if (key === drawn) return;
    drawn = key;
    const context = canvas.getContext("2d");
    if (!event) return context.clearRect(0, 0, canvas.width, canvas.height);
    [canvas.width, canvas.height] = event.plane;
    place(event.plane);
    for (const object of event.objects) {
      const crop = object.crop ?? [0, 0, object.width, object.height];
      context.putImageData(unpack(object, event.palette), object.x - crop[0], object.y - crop[1], ...crop);
    }
  };

  const watch = (run) => {
    if (run !== watching) return;
    draw();
    requestAnimationFrame(() => watch(run));
  };

  const hide = () => {
    stream = null;
    watching++;
    if (canvas) canvas.style.display = "none";
  };

  return {
    hide,
    show(next) {
      if (!canvas) {
        canvas = document.createElement("canvas");
        canvas.style.pointerEvents = "none";
        video.after(canvas);
      }
      canvas.style.display = "block";
      if (stream === next) return true;
      stream = next;
      drawn = null;
      watch(++watching);
      return true;
    },
    setFit(mode) {
      fit = mode;
      draw();
    },
    retime(delay, speed) {
      toStreamTime = (time) => (time - delay) / speed;
      draw();
    },
  };
};
