export const place = (img, item) => {
  const [x, y, w, h] = item.rect;
  const [cx, cy, cw, ch] = item.clip;
  const style = img.style;
  style.left = `${x}px`;
  style.top = `${y}px`;
  style.width = `${w}px`;
  style.height = `${h}px`;
  style.borderRadius = `${item.radius}px`;
  style.objectFit = item.contain ? "contain" : "cover";
  style.objectPosition = `${item.anchor[0] * 100}% ${item.anchor[1] * 100}%`;
  style.background = item.contain ? "transparent" : "";
  const top = Math.max(cy - y, 0);
  const left = Math.max(cx - x, 0);
  const right = Math.max(x + w - (cx + cw), 0);
  const bottom = Math.max(y + h - (cy + ch), 0);
  style.clipPath = `inset(${top}px ${right}px ${bottom}px ${left}px round ${item.radius}px)`;
};

const launchClip = fetch("./launch.webp")
  .then((response) => (response.ok ? response.blob() : null))
  .catch(() => null);

export function mountArtwork(app, below, above, trailer) {
  const pools = { below: [], above: [] };
  let launch = null;

  const syncLaunch = (item) => {
    if (!item) {
      if (launch) {
        URL.revokeObjectURL(launch.src);
        launch.remove();
        launch = null;
      }
      return;
    }
    if (!launch) {
      const img = document.createElement("img");
      img.alt = "";
      img.style.zIndex = "1";
      above.append(img);
      launch = img;
      launchClip.then((blob) => {
        if (blob && launch === img) img.src = URL.createObjectURL(blob);
      });
    }
    place(launch, item);
    launch.style.display = "block";
    launch.style.opacity = item.launch;
  };

  const sync = (pool, layer, items) => {
    while (pool.length < items.length) {
      const img = document.createElement("img");
      img.alt = "";
      img.decoding = "async";
      img.referrerPolicy = "no-referrer";
      img.onerror = () => {
        img.style.visibility = "hidden";
        console.warn(`[fluxa] dom image failed: ${img.dataset.src}`);
      };
      img.onload = () => (img.style.visibility = "visible");
      layer.append(img);
      pool.push(img);
    }
    pool.forEach((img, index) => {
      const item = items[index];
      if (!item) {
        img.style.display = "none";
        return;
      }
      img.style.display = "block";
      if (img.dataset.src !== item.url) {
        img.dataset.src = item.url;
        img.src = item.url.replace(/^http:\/\//, "https://");
      }
      place(img, item);
    });
  };

  return () => {
    const json = app.take_dom_images();
    if (json === undefined || json === null) return;
    const items = JSON.parse(json);
    trailer.place(items.find((item) => item.video));
    sync(pools.below, below, items.filter((item) => !item.contain && !item.video));
    sync(pools.above, above, items.filter((item) => item.contain && item.launch === undefined));
    syncLaunch(items.find((item) => item.launch !== undefined));
  };
}
