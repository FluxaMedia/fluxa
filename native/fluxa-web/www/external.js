const isAndroid = () => /Android/i.test(navigator.userAgent);
const isApple = () => /iPhone|iPad|iPod/i.test(navigator.userAgent)
  || (/Macintosh/i.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

const infuse = ({ url, title, subtitles, positionMs }) => {
  const query = new URLSearchParams({ url, filename: title });
  if (positionMs > 0) query.set("position", Math.floor(positionMs / 1000));
  if (subtitles.length) query.set("sub", subtitles[0]);
  return `infuse://x-callback-url/play?${query.toString().replace(/\+/g, "%20")}`;
};

const vlc = ({ url }) => `vlc-x-callback://x-callback-url/stream?url=${encodeURIComponent(url)}`;

const intent = ({ app, url, title, positionMs }) => {
  const target = new URL(url);
  target.hash = "";
  const scheme = target.protocol.slice(0, -1);
  const extras = [
    `scheme=${scheme}`,
    "action=android.intent.action.VIEW",
    "type=video/*",
    `S.title=${encodeURIComponent(title)}`,
  ];
  if (positionMs > 0) extras.push(`i.position=${positionMs}`);
  if (app === "vlc") extras.push("package=org.videolan.vlc");
  return `intent://${target.href.slice(scheme.length + 3)}#Intent;${extras.join(";")};end`;
};

const playlist = ({ url, title, headers, positionMs }) => {
  const line = (value) => String(value).replace(/[\r\n]+/g, " ");
  const header = (wanted) => Object.entries(headers).find(([name]) => name.toLowerCase() === wanted)?.[1];
  const lines = ["#EXTM3U", `#EXTINF:-1,${line(title)}`];
  if (positionMs > 0) lines.push(`#EXTVLCOPT:start-time=${Math.floor(positionMs / 1000)}`);
  const referrer = header("referer");
  if (referrer) lines.push(`#EXTVLCOPT:http-referrer=${line(referrer)}`);
  const agent = header("user-agent");
  if (agent) lines.push(`#EXTVLCOPT:http-user-agent=${line(agent)}`);
  lines.push(line(url), "");
  return lines.join("\n");
};

const download = (request) => {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([playlist(request)], { type: "audio/x-mpegurl" }));
  link.download = `${request.title.replace(/[\\/:*?"<>|\r\n]+/g, " ").trim() || "stream"}.m3u`;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
};

export const openExternal = (request) => {
  if (isAndroid()) location.href = intent(request);
  else if (isApple()) location.href = request.app === "infuse" ? infuse(request) : vlc(request);
  else if (request.app === "infuse") location.href = infuse(request);
  else download(request);
};
