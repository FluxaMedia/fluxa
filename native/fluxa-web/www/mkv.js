const SEGMENT = 0x18538067;
const SEEK_HEAD = 0x114d9b74;
const SEEK = 0x4dbb;
const CUES = 0x1c53bb6b;
const CUE_POINT = 0xbb;
const CUE_POSITIONS = 0xb7;
const INFO = 0x1549a966;
const TRACKS = 0x1654ae6b;
const ATTACHMENTS = 0x1941a469;
const CLUSTER = 0x1f43b675;
const TIMESTAMP_SCALE = 0x2ad7b1;
const TIMESTAMP = 0xe7;
const BLOCK_GROUP = 0xa0;
const BLOCK = 0xa1;
const SIMPLE_BLOCK = 0xa3;
const BLOCK_DURATION = 0x9b;
const TRACK_ENTRY = 0xae;
const ATTACHED_FILE = 0x61a7;
const CONTENT_ENCODINGS = 0x6d80;
const EBML_MAGIC = [0x1a, 0x45, 0xdf, 0xa3];
const CLUSTER_MAGIC = [0x1f, 0x43, 0xb6, 0x75];
const LARGEST = 128 * 1024 * 1024;
const UNTIMED = 5000;
const LONGEST = 60000;
const PREROLL_LINES = 60;
const FORMATS = { "S_TEXT/ASS": "ass", "S_TEXT/SSA": "ass", "S_ASS": "ass", "S_SSA": "ass", "S_TEXT/UTF8": "subrip", "S_HDMV/PGS": "pgs" };
const FONT = /font|truetype|opentype|\.(ttf|otf|ttc)$/i;

const text = new TextDecoder();

const vint = (bytes, at, keepMarker) => {
  const first = bytes[at];
  if (first === undefined) return null;
  if (first === 0) return { length: 1, value: -1 };
  const length = Math.clz32(first) - 23;
  if (at + length > bytes.length) return null;
  let value = keepMarker ? first : first & (0xff >> length);
  let unknown = !keepMarker && value === 0xff >> length;
  for (let i = 1; i < length; i++) {
    value = value * 256 + bytes[at + i];
    unknown &&= bytes[at + i] === 0xff;
  }
  return { length, value: unknown ? -1 : value };
};

const header = (bytes, at) => {
  const id = vint(bytes, at, true);
  if (!id) return null;
  const size = vint(bytes, at + id.length, false);
  if (!size) return null;
  return { id: id.value, size: size.value, data: at + id.length + size.length };
};

function* children(bytes) {
  for (let at = 0; at < bytes.length; ) {
    const element = header(bytes, at);
    if (!element || element.size < 0) return;
    at = element.data + element.size;
    yield [element.id, bytes.subarray(element.data, at)];
  }
}

const uint = (bytes) => bytes.reduce((total, byte) => total * 256 + byte, 0);

const inflate = async (bytes) =>
  new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate"))).arrayBuffer());

const decoder = (entry) => {
  const encodings = entry.get(CONTENT_ENCODINGS);
  if (!encodings) return (bytes) => bytes;
  const nested = (bytes, id) => [...children(bytes)].find(([child]) => child === id)?.[1];
  const encoding = nested(encodings, 0x6240);
  const compression = encoding && nested(encoding, 0x5034);
  if (!compression) return null;
  const algorithm = uint(nested(compression, 0x4254) ?? []);
  if (algorithm === 0) return inflate;
  if (algorithm !== 3) return null;
  const prefix = (nested(compression, 0x4255) ?? new Uint8Array()).slice();
  return (bytes) => {
    const whole = new Uint8Array(prefix.length + bytes.length);
    whole.set(prefix);
    whole.set(bytes, prefix.length);
    return whole;
  };
};

const matches = (bytes, at, magic) => magic.every((byte, i) => bytes[at + i] === byte);

const field = (bytes, id) => [...children(bytes)].find(([child]) => child === id)?.[1];

const rgba = (y, cr, cb, alpha, hd) => {
  const luma = 1.164 * (y - 16);
  const [red, green, blue, cross] = hd ? [1.793, 0.533, 2.112, 0.213] : [1.596, 0.813, 2.017, 0.392];
  const clamp = (value) => Math.max(0, Math.min(255, Math.round(value)));
  const r = clamp(luma + red * (cr - 128));
  const g = clamp(luma - green * (cr - 128) - cross * (cb - 128));
  const b = clamp(luma + blue * (cb - 128));
  return ((alpha << 24) | (b << 16) | (g << 8) | r) >>> 0;
};

const displaySets = () => {
  const objects = new Map();
  const palettes = new Map();
  return (bytes) => {
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    let composition = null;
    for (let at = 0; at + 3 <= bytes.length; ) {
      const type = bytes[at];
      const body = at + 3;
      at = body + view.getUint16(at + 1);
      if (type === 0x16) {
        if (bytes[body + 7] & 0x80) {
          objects.clear();
          palettes.clear();
        }
        composition = { plane: [view.getUint16(body), view.getUint16(body + 2)], palette: bytes[body + 9], places: [] };
        let next = body + 11;
        for (let i = 0; i < bytes[body + 10]; i++) {
          const cropped = bytes[next + 3] & 0x80;
          composition.places.push({
            id: view.getUint16(next),
            x: view.getUint16(next + 4),
            y: view.getUint16(next + 6),
            crop: cropped ? [8, 10, 12, 14].map((offset) => view.getUint16(next + offset)) : null,
          });
          next += cropped ? 16 : 8;
        }
      } else if (type === 0x14) {
        const palette = palettes.get(bytes[body])?.slice() ?? new Uint32Array(256);
        const hd = !composition || composition.plane[1] > 576;
        for (let next = body + 2; next + 5 <= at; next += 5) {
          palette[bytes[next]] = rgba(bytes[next + 1], bytes[next + 2], bytes[next + 3], bytes[next + 4], hd);
        }
        palettes.set(bytes[body], palette);
      } else if (type === 0x15) {
        const id = view.getUint16(body);
        if (bytes[body + 3] & 0x80) {
          const size = { width: view.getUint16(body + 7), height: view.getUint16(body + 9) };
          objects.set(id, { ...size, rle: bytes.slice(body + 11, at) });
        } else {
          const object = objects.get(id);
          if (!object) continue;
          const rle = new Uint8Array(object.rle.length + at - body - 4);
          rle.set(object.rle);
          rle.set(bytes.subarray(body + 4, at), object.rle.length);
          object.rle = rle;
        }
      }
    }
    const palette = composition && palettes.get(composition.palette);
    if (!composition) return null;
    return {
      plane: composition.plane,
      palette,
      objects: composition.places.flatMap(({ id, x, y, crop }) => {
        const object = palette && objects.get(id);
        return object?.width && object.height ? [{ ...object, x, y, crop }] : [];
      }),
    };
  };
};

export const createSubtitles = (address) => {
  const tracks = [];
  const fonts = [];
  const events = [];
  const seen = new Set();
  const listeners = new Set();
  const parked = new Map();
  let scale = 1000000;
  let foreign = false;
  let segment = 0;
  let cuesAt = 0;
  let cues = null;
  let following;

  const wanted = new Map();

  const addTracks = (bytes) => {
    for (const [id, body] of children(bytes)) {
      if (id !== TRACK_ENTRY) continue;
      const entry = new Map(children(body));
      const number = uint(entry.get(0xd7) ?? []);
      const format = FORMATS[text.decode(entry.get(0x86) ?? new Uint8Array())];
      const decode = format && decoder(entry);
      if (!decode || wanted.has(number) || uint(entry.get(0x83) ?? []) !== 17) continue;
      const string = (key) => text.decode(entry.get(key) ?? new Uint8Array()).replace(/\0+$/, "");
      const track = {
        number,
        format,
        language: string(0x22b59d) || (entry.has(0x22b59c) ? string(0x22b59c) : "eng"),
        title: string(0x536e),
        forced: uint(entry.get(0x55aa) ?? []) === 1,
        header: format === "ass" ? text.decode(entry.get(0x63a2) ?? new Uint8Array()) : "",
        decode,
      };
      wanted.set(number, track);
      tracks.push(track);
    }
  };

  const addFonts = (bytes) => {
    for (const [id, body] of children(bytes)) {
      if (id !== ATTACHED_FILE) continue;
      const file = new Map(children(body));
      const name = text.decode(file.get(0x466e) ?? new Uint8Array());
      const type = text.decode(file.get(0x4660) ?? new Uint8Array());
      const data = file.get(0x465c);
      if (data && (FONT.test(type) || FONT.test(name))) fonts.push({ name, data: data.slice() });
    }
  };

  const index = (bytes) => {
    for (const [id, body] of children(bytes)) {
      if (id === SEEK && uint(field(body, 0x53ab) ?? []) === CUES) cuesAt = segment + uint(field(body, 0x53ac) ?? []);
    }
  };

  const range = async (from, length) => {
    const response = await fetch(address, { headers: { Range: `bytes=${from}-${from + length - 1}` } });
    if (response.status !== 206) throw new Error(`range refused: ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  };

  const element = async (at) => {
    const start = await range(at, 16);
    const found = header(start, 0);
    if (!found || found.size < 0 || found.size > LARGEST) throw new Error("no element there");
    return { ...found, at, body: () => range(at + found.data, found.size) };
  };

  const loadCues = async () => {
    const list = [];
    const found = await element(cuesAt);
    if (found.id !== CUES) return list;
    for (const [id, point] of children(await found.body())) {
      if (id !== CUE_POINT) continue;
      const time = uint(field(point, 0xb3) ?? []);
      for (const [child, body] of children(point)) {
        const number = child === CUE_POSITIONS && uint(field(body, 0xf7) ?? []);
        const relative = number && field(body, 0xf0);
        if (!relative || !wanted.has(number)) continue;
        const duration = field(body, 0xb2);
        list.push({
          number,
          time: (time * scale) / 1000000,
          ticks: time,
          cluster: segment + uint(field(body, 0xf1) ?? []),
          relative: uint(relative),
          duration: duration ? (uint(duration) * scale) / 1000000 : null,
        });
      }
    }
    return list;
  };

  const fetchBlock = async (cue, clusters) => {
    if (!clusters.has(cue.cluster)) clusters.set(cue.cluster, element(cue.cluster));
    const cluster = await clusters.get(cue.cluster);
    const found = await element(cue.cluster + cluster.data + cue.relative);
    const body = await found.body();
    const block = found.id === BLOCK_GROUP ? field(body, BLOCK) : found.id === SIMPLE_BLOCK ? body : null;
    if (!block) return;
    const number = vint(block, 0, false);
    const relative = ((block[number.length] << 24) >> 16) | block[number.length + 1];
    const length = found.id === BLOCK_GROUP ? field(body, BLOCK_DURATION) : null;
    await emit(block, cue.ticks - relative, length ? uint(length) : null, newReader());
  };

  const preroll = async (seconds) => {
    const track = wanted.get(following);
    if (!track || !cuesAt || !address) return;
    const time = seconds * 1000;
    const mine = (await (cues ??= loadCues())).filter((cue) => cue.number === track.number && cue.time < time);
    const showing =
      track.format === "pgs"
        ? mine.slice(-1)
        : mine.filter((cue) =>
            cue.duration === null ? cue.time > time - LONGEST : cue.time + cue.duration > time,
          );
    const clusters = new Map();
    await Promise.all(showing.slice(-PREROLL_LINES).map((cue) => fetchBlock(cue, clusters)));
  };

  const newReader = () => ({ sets: new Map(), order: Promise.resolve() });

  const emit = async (block, cluster, duration, reader) => {
    const number = vint(block, 0, false);
    const track = wanted.get(number.value);
    if (!track) return;
    const relative = ((block[number.length] << 24) >> 16) | block[number.length + 1];
    const start = ((cluster + relative) * scale) / 1000000;
    const length = duration === null ? UNTIMED : (duration * scale) / 1000000;
    const payload = block.slice(number.length + 3);
    const key = `${track.number}:${start}:${payload.length}:${payload.slice(0, 16)}`;
    if (seen.has(key)) return;
    seen.add(key);
    const unpacked = track.decode(payload);
    let event;
    if (track.format === "pgs") {
      const compose = reader.sets.get(track.number) ?? displaySets();
      reader.sets.set(track.number, compose);
      reader.order = reader.order.then(async () => compose(await unpacked));
      const set = await reader.order;
      if (!set) return;
      event = { track: track.number, start, ...set };
    } else {
      const line = text.decode(await unpacked).replace(/\0+$/, "");
      event = { track: track.number, start, duration: length, text: line };
    }
    events.push(event);
    for (const listener of listeners) listener(event);
  };

  const parse = (state, chunk) => {
    let bytes = chunk;
    if (state.rest.length) {
      bytes = new Uint8Array(state.rest.length + chunk.length);
      bytes.set(state.rest);
      bytes.set(chunk, state.rest.length);
    }
    let at = 0;
    const base = state.end - state.rest.length;
    state.end += chunk.length;
    const keep = () => {
      state.rest = bytes.slice(at);
    };
    const flush = () => {
      if (state.group && base + at >= state.group.end) {
        if (state.group.block) emit(state.group.block, state.cluster, state.group.duration, state.reader);
        state.group = null;
      }
    };
    for (;;) {
      if (state.skip) {
        const step = Math.min(state.skip, bytes.length - at);
        at += step;
        state.skip -= step;
        if (state.skip) return (state.rest = new Uint8Array());
      }
      flush();
      if (state.lost) {
        for (; at + 16 <= bytes.length; at++) {
          if (!matches(bytes, at, CLUSTER_MAGIC)) continue;
          const found = header(bytes, at);
          if (!found || (bytes[found.data] !== TIMESTAMP && bytes[found.data] !== 0xbf)) continue;
          state.lost = false;
          break;
        }
        if (state.lost) return keep();
      }
      const element = header(bytes, at);
      if (!element) return keep();
      const { id, size, data } = element;
      if (id === SEGMENT || id === CLUSTER) {
        if (id === SEGMENT) segment = base + data;
        at = data;
        continue;
      }
      if (size < 0 || size > LARGEST) {
        state.lost = true;
        at = data;
        continue;
      }
      if (id === BLOCK_GROUP) {
        state.group = { end: base + data + size, block: null, duration: null };
        at = data;
        continue;
      }
      if (id === BLOCK || id === SIMPLE_BLOCK) {
        const number = vint(bytes, data, false);
        if (!number) return keep();
        if (!wanted.has(number.value)) {
          at = data;
          state.skip = size;
          continue;
        }
      } else if (![SEEK_HEAD, INFO, TRACKS, ATTACHMENTS, TIMESTAMP, BLOCK_DURATION].includes(id)) {
        at = data;
        state.skip = size;
        continue;
      }
      if (data + size > bytes.length) return keep();
      const body = bytes.subarray(data, data + size);
      at = data + size;
      if (id === TIMESTAMP) state.cluster = uint(body);
      else if (id === SEEK_HEAD) index(body);
      else if (id === INFO) scale = uint(new Map(children(body)).get(TIMESTAMP_SCALE) ?? []) || scale;
      else if (id === TRACKS) addTracks(body);
      else if (id === ATTACHMENTS && !fonts.length) addFonts(body);
      else if (id === BLOCK_DURATION && state.group) state.group.duration = uint(body);
      else if (id === BLOCK && state.group) state.group.block = body.slice();
      else if (id === SIMPLE_BLOCK) emit(body.slice(), state.cluster, null, state.reader);
    }
  };

  const watch = (start) => {
    let state = parked.get(start);
    parked.delete(start);
    state ??= { end: start, rest: new Uint8Array(), skip: 0, cluster: 0, group: null, reader: newReader(), lost: start > 0, fresh: start === 0 };
    return new TransformStream({
      transform(chunk, controller) {
        controller.enqueue(chunk);
        if (foreign) return;
        if (state.fresh && chunk.length >= 4) {
          state.fresh = false;
          if (!matches(chunk, 0, EBML_MAGIC)) return void (foreign = true);
        }
        parked.delete(state.end);
        parse(state, chunk);
        parked.set(state.end, state);
      },
    });
  };

  return {
    tracks,
    fonts,
    preroll(seconds) {
      preroll(seconds).catch((error) => console.warn(`[fluxa] earlier subtitle lines not read: ${error}`));
    },
    follow(number, seconds) {
      if (number === following) return;
      following = number;
      this.preroll(seconds);
    },
    async fetch(input, init) {
      const response = await fetch(input, init);
      const start = /bytes=(\d+)-/.exec(new Headers(init?.headers).get("range") ?? "");
      if (response.status !== 206 || !response.body || !start) return response;
      return new Response(response.body.pipeThrough(watch(Number(start[1]))), {
        status: response.status,
        headers: response.headers,
      });
    },
    listen(listener) {
      for (const event of events) listener(event);
      listeners.add(listener);
    },
  };
};
