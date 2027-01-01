import { createSubtitles } from "./mkv.js";

const AHEAD = 30;
const BEHIND = 20;
const POLL = 200;
const CACHE_BYTES = 64 * 1024 * 1024;
const RETRIES = 5;

const DECODERS = {
  ac3: ["@mediabunny/ac3", "registerAc3Decoder"],
  eac3: ["@mediabunny/ac3", "registerAc3Decoder"],
  dts: ["@mediabunny/dts", "registerDtsDecoder"],
  truehd: ["@mediabunny/truehd", "registerTrueHdDecoder"],
};

const ENCODERS = [
  { codec: "flac", type: "flac", module: "@mediabunny/flac-encoder", register: "registerFlacEncoder" },
  { codec: "aac", type: "mp4a.40.2", module: "@mediabunny/aac-encoder", register: "registerAacEncoder" },
];

const Source = globalThis.MediaSource ?? globalThis.ManagedMediaSource;
const registered = new Set();

const sleep = (time) => new Promise((resolve) => setTimeout(resolve, time));

const mp4 = (kind, codec) => `${kind}/mp4; codecs="${codec}"`;

const ranged = async (url) => {
  const abort = new AbortController();
  try {
    const response = await fetch(url, { headers: { Range: "bytes=0-1" }, signal: abort.signal });
    return response.status === 206 ? response.url : null;
  } catch {
    return null;
  } finally {
    abort.abort();
  }
};

const register = async (module, name) => {
  if (registered.has(name)) return;
  const extension = await import(module);
  extension[name]();
  registered.add(name);
};

const planAudio = async (mb, track) => {
  const codec = await track.getCodec();
  if (!codec) return null;
  const parameter = await track.getCodecParameterString();
  if (parameter && Source.isTypeSupported(mp4("audio", parameter))) {
    return { track, codec, mime: mp4("audio", parameter), copy: true };
  }
  if (DECODERS[codec]) await register(...DECODERS[codec]);
  if (!(await track.canDecode())) return null;
  const shape = {
    numberOfChannels: await track.getNumberOfChannels(),
    sampleRate: await track.getSampleRate(),
  };
  for (const encoder of ENCODERS) {
    const mime = mp4("audio", encoder.type);
    if (!Source.isTypeSupported(mime)) continue;
    await register(encoder.module, encoder.register);
    if (await mb.canEncodeAudio(encoder.codec, shape)) return { track, codec: encoder.codec, mime, copy: false };
  }
  return null;
};

const describe = async (track) => {
  const code = await track.getLanguageCode();
  let language = "";
  if (code && code !== "und") {
    try {
      language = new Intl.Locale(code).language;
    } catch {
      language = code;
    }
  }
  const disposition = await track.getDisposition();
  return {
    language,
    title: (await track.getName()) ?? "",
    default: disposition.default,
    commentary: disposition.commentary,
    codec: await track.getCodec(),
    channels: await track.getNumberOfChannels(),
  };
};

const playsAsIs = async (video, input, picture, sounds) => {
  const codecs = [];
  for (const track of [picture, sounds[0]]) {
    if (!track) continue;
    const parameter = await track.getCodecParameterString();
    if (!parameter) return false;
    codecs.push(parameter);
  }
  const container = (await input.getFormat()).mimeType;
  return video.canPlayType(`${container}; codecs="${codecs.join(",")}"`) === "probably";
};

export const openEngine = async ({ url, video, language, onError, force, audio, at }) => {
  const address = Source && (await ranged(url));
  if (!address) return null;
  const mb = await import("mediabunny");
  let offline = false;
  const subtitles = createSubtitles(address);
  const source = new mb.UrlSource(address, {
    maxCacheSize: CACHE_BYTES,
    fetchFn: subtitles.fetch,
    getRetryDelay: (attempt) => {
      if (attempt < RETRIES) return 2 ** attempt / 2;
      offline = true;
      return null;
    },
  });
  const input = new mb.Input({ source, formats: mb.ALL_FORMATS });
  try {
    const options = { subtitles, video, language, force, audio, at, onError: () => onError(offline) };
    const engine = await build(mb, input, options);
    if (!engine || engine.native) input.dispose();
    return engine;
  } catch (error) {
    console.warn(`[fluxa] engine did not open: ${error}`);
    input.dispose();
    return null;
  }
};

const build = async (mb, input, { subtitles, video, language, onError, force, audio, at }) => {
  if (!(await input.canRead())) return null;
  const picture = await input.getPrimaryVideoTrack();
  const sounds = await input.getAudioTracks();
  if (!picture) return null;
  if (!force && (await playsAsIs(video, input, picture, sounds))) {
    const switchable = sounds.length > 1 && !video.audioTracks;
    if (!subtitles.tracks.length && !switchable) return null;
    return { native: true, subtitles, audioTracks: switchable ? await Promise.all(sounds.map(describe)) : [] };
  }

  const pictureCodec = await picture.getCodec();
  const pictureParameter = await picture.getCodecParameterString();
  if (!pictureCodec || !pictureParameter || !Source.isTypeSupported(mp4("video", pictureParameter))) return null;

  const tracks = await Promise.all(sounds.map(describe));
  const order = tracks
    .map((track, index) => ({
      index,
      rank: (index === audio ? 8 : 0) + (language && track.language === language ? 4 : 0) + (track.commentary ? 0 : 2) + (track.default ? 1 : 0),
    }))
    .sort((a, b) => b.rank - a.rank || a.index - b.index);
  let selected = -1;
  let plan = null;
  for (const { index } of order) {
    plan = await planAudio(mb, sounds[index]);
    if (plan) {
      selected = index;
      break;
    }
  }

  if (sounds.length && !plan && (await playsAsIs(video, input, picture, sounds))) return null;

  const duration =
    (await input.getDurationFromMetadata()) ?? (await input.computeDuration());

  const media = new Source();
  const address = URL.createObjectURL(media);
  const opened = new Promise((resolve) => media.addEventListener("sourceopen", resolve, { once: true }));
  if (globalThis.ManagedMediaSource === Source) video.disableRemotePlayback = true;
  const from = Math.min(at?.() ?? 0, duration);
  video.src = address;
  await opened;
  media.duration = duration;

  let closed = false;

  const fail = (error) => {
    if (closed) return;
    console.warn(`[fluxa] engine failed: ${error} ${error?.stack ?? ""}`);
    onError();
  };

  const createLane = (mime) => {
    const buffer = media.addSourceBuffer(mime);
    const lane = { buffer, generation: 0, done: false, queue: Promise.resolve() };

    const settled = () => new Promise((resolve) => buffer.addEventListener("updateend", resolve, { once: true }));

    lane.run = (operation) => {
      const result = lane.queue.then(() => (closed ? undefined : operation()));
      lane.queue = result.catch(fail);
      return result;
    };

    lane.remove = async (from, to) => {
      if (media.readyState === "closed" || !buffer.buffered.length || to <= from) return;
      const finished = settled();
      buffer.remove(from, to);
      await finished;
    };

    lane.append = async (data, stale) => {
      while (!stale()) {
        const finished = settled();
        try {
          buffer.appendBuffer(data);
        } catch (error) {
          if (error.name !== "QuotaExceededError") throw error;
          await lane.remove(0, video.currentTime - 2);
          await sleep(POLL);
          continue;
        }
        await finished;
        startAtFirstFrame();
        return;
      }
    };

    return lane;
  };

  const startAtFirstFrame = () => {
    const ranges = video.buffered;
    if (video.seeking || !ranges.length) return;
    const start = ranges.start(0);
    if (video.currentTime < start && start - video.currentTime < 1) video.currentTime = start;
  };

  const lanes = [];
  const pictureLane = createLane(mp4("video", pictureParameter));
  lanes.push(pictureLane);
  const soundLane = plan ? createLane(plan.mime) : null;
  if (soundLane) lanes.push(soundLane);

  const finish = () => {
    if (closed || media.readyState !== "open" || !lanes.every((lane) => lane.done)) return;
    if (lanes.some((lane) => lane.buffer.updating)) return;
    media.endOfStream();
  };

  const room = async (lane, timestamp, stale) => {
    while (!stale() && timestamp > video.currentTime + AHEAD) {
      const ranges = lane.buffer.buffered;
      if (ranges.length && ranges.start(0) < video.currentTime - BEHIND * 1.5) {
        await lane.run(() => lane.remove(0, video.currentTime - BEHIND));
      }
      await sleep(POLL);
    }
  };

  const copy = async ({ lane, track, sink, first, from, packets, output, stale }) => {
    await output.start();
    const meta = { decoderConfig: await track.getDecoderConfig() };
    for await (const packet of sink.packets(first)) {
      if (stale()) return;
      await room(lane, packet.timestamp, stale);
      if (packet.timestamp >= Math.max(0, from)) await packets.add(packet, meta);
    }
  };

  const feedPicture = async (lane, output, from, stale) => {
    const sink = new mb.EncodedPacketSink(picture);
    const packets = new mb.EncodedVideoPacketSource(pictureCodec);
    output.addVideoTrack(packets);
    const first = (await sink.getKeyPacket(from)) ?? (await sink.getFirstPacket());
    await copy({ lane, track: picture, sink, first, from: first.timestamp, packets, output, stale });
  };

  const feedSound = (current) => async (lane, output, from, stale) => {
    if (current.copy) {
      const sink = new mb.EncodedPacketSink(current.track);
      const packets = new mb.EncodedAudioPacketSource(current.codec);
      output.addAudioTrack(packets);
      const first = (await sink.getPacket(from)) ?? (await sink.getFirstPacket());
      return copy({ lane, track: current.track, sink, first, from: 0, packets, output, stale });
    }
    const encoded = new mb.AudioSampleSource({ codec: current.codec, bitrate: mb.QUALITY_HIGH });
    output.addAudioTrack(encoded);
    await output.start();
    for await (const sample of new mb.AudioSampleSink(current.track).samples(from)) {
      try {
        if (stale()) return;
        await room(lane, sample.timestamp, stale);
        if (sample.timestamp >= 0) await encoded.add(sample);
      } finally {
        sample.close();
      }
    }
  };

  const pump = async (lane, feed, from) => {
    const generation = lane.generation;
    const stale = () => closed || generation !== lane.generation;
    const output = new mb.Output({
      format: new mb.Mp4OutputFormat({ fastStart: "fragmented", minimumFragmentDuration: 1 }),
      target: new mb.StreamTarget(
        new WritableStream({
          write: ({ data }) => {
            const bytes = data.slice();
            return lane.run(() => lane.append(bytes, stale));
          },
        }),
      ),
    });
    try {
      await feed(lane, output, from, stale);
      if (stale()) return await output.cancel();
      await output.finalize();
      lane.done = true;
      await lane.run(finish);
    } catch (error) {
      if (!stale()) fail(error);
    }
  };

  const clear = (lane) => {
    lane.generation++;
    lane.done = false;
    return lane.run(async () => {
      if (media.readyState === "open") lane.buffer.abort();
      await lane.remove(0, Infinity);
    });
  };

  const begin = (from) => {
    pump(pictureLane, feedPicture, from);
    if (soundLane) pump(soundLane, feedSound(plan), from);
  };

  let pending = null;
  let seeks = 0;

  const seek = async (time, prepare) => {
    const request = ++seeks;
    pending = Math.min(Math.max(0, time), duration);
    const cleared = lanes.map(clear);
    if (prepare) cleared.push(prepare());
    await Promise.all(cleared).catch(fail);
    if (closed || request !== seeks) return;
    const target = pending;
    pending = null;
    video.currentTime = target;
    subtitles.preroll(target);
    begin(target);
  };

  if (from) {
    video.currentTime = from;
    subtitles.preroll(from);
  }
  begin(from);

  let switching = 0;

  return {
    subtitles,
    position: () => pending ?? video.currentTime,
    seek,
    audioTracks: () => tracks.map((track, index) => ({ ...track, selected: index === selected })),
    async selectAudio(index) {
      if (!soundLane || index === selected || !sounds[index]) return;
      const request = ++switching;
      const next = await planAudio(mb, sounds[index]).catch(fail);
      if (!next || closed || request !== switching) return;
      if (next.mime !== plan.mime && !soundLane.buffer.changeType) return;
      selected = index;
      plan = next;
      await seek(pending ?? video.currentTime, () => soundLane.run(() => soundLane.buffer.changeType?.(next.mime)));
    },
    destroy() {
      closed = true;
      URL.revokeObjectURL(address);
      input.dispose();
    },
  };
};
