using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using Tizen.Applications;

namespace EsProbe
{
    internal static class Log
    {
        private static Socket sock;
        private static EndPoint to;
        private static string path;
        private static int seq;
        private static readonly object Gate = new object();
        private static readonly Stopwatch Clock = Stopwatch.StartNew();

        public static void Open(string res, string data)
        {
            path = Path.Combine(data, "esprobe.log");
            try
            {
                string target = File.ReadAllText(Path.Combine(res, "log-host.txt")).Trim();
                int colon = target.LastIndexOf(':');
                to = new IPEndPoint(IPAddress.Parse(target.Substring(0, colon)), int.Parse(target.Substring(colon + 1), CultureInfo.InvariantCulture));
                sock = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            }
            catch (Exception e)
            {
                Line("udp log off: " + e.Message);
            }
        }

        public static void Line(string msg)
        {
            lock (Gate)
            {
                string line = "esprobe " + (seq++) + " +" + Clock.ElapsedMilliseconds + "ms " + msg;
                try { Tizen.Log.Info("ESPROBE", line); } catch (Exception) { }
                try { if (path != null) File.AppendAllText(path, line + "\n"); } catch (Exception) { }
                try { if (sock != null) sock.SendTo(Encoding.UTF8.GetBytes(line), to); } catch (Exception) { }
            }
        }
    }

    internal sealed class ClipSpec
    {
        public string Name;
        public string File;
        public int Mime;
        public bool Hevc;
        public int Width;
        public int Height;
        public int ColorSpace;
        public List<byte[]> Units;
    }

    internal sealed class Knobs
    {
        public int LowLatency = -1;
        public double Rate;
        public bool Hold;
        public bool Bare;
        public bool Overlay;
        public int Loops = 1;
        public int AudioMime = -1;
        public int Fps;
        public long Offset;
        public int CodecType = -1;
        public bool NoStart;
        public int Mode = 2;
        public uint ScaleW;
        public uint ScaleH;

        public override string ToString()
        {
            return (Mode == 1 ? "copy " : Mode == 3 ? "scale " + ScaleW + "x" + ScaleH + " " : "ref ") + "ll=" + (LowLatency < 0 ? "-" : "0x" + LowLatency.ToString("x")) + " rate=" + Rate + (Hold ? " hold" : "") + (Bare ? " bare" : "") + (Overlay ? " overlay x" + Loops : "") + (Fps > 0 ? " fps=" + Fps : "") + (Offset != 0 ? " offset=" + Offset : "") + (CodecType >= 0 ? " codec=" + CodecType : "") + (NoStart ? " nostart" : "") + (AudioMime >= 0 ? " pcm=" + AudioMime : "");
        }
    }

    internal sealed class Scenario
    {
        public static WlWindow Window;
        public static Knobs Knobs = new Knobs();
        private readonly Knobs knobs = Knobs;
        private readonly List<IntPtr> held = new List<IntPtr>();
        private long startMs = -1;
        private readonly IntPtr h;
        private readonly int mode;
        private readonly ClipSpec clip;
        private readonly List<byte[]> units;
        private readonly GlSink gl;
        private readonly ManualResetEventSlim readyToPrepare = new ManualResetEventSlim(false);
        private readonly ManualResetEventSlim prepared = new ManualResetEventSlim(false);
        private readonly ManualResetEventSlim audioReady = new ManualResetEventSlim(false);
        private readonly ManualResetEventSlim eos = new ManualResetEventSlim(false);
        private readonly Stopwatch clock = Stopwatch.StartNew();
        private volatile bool prepareOk;
        private volatile bool stopFeeding;
        private int decoded;
        private int mapped;
        private long firstDecodedMs = -1;
        private long lastDecodedMs = -1;

        private static readonly List<object> Keep = new List<object>();

        public static readonly List<string> Summary = new List<string>();

        private Scenario(IntPtr h, int mode, ClipSpec clip, GlSink gl)
        {
            this.h = h;
            this.mode = mode;
            this.clip = clip;
            this.units = clip.Units;
            this.gl = gl;
        }

        public static void Run(ClipSpec clip, int mode, Import import, GlSink gl)
        {
            string tag = clip.Name + "/" + ModeName(mode) + "/" + import;
            gl.Method = import;
            gl.ColorSpace = clip.ColorSpace;
            IntPtr h = Es.esplusplayer_create();
            Log.Line(tag + " create -> 0x" + h.ToString("x"));
            if (h == IntPtr.Zero) return;
            var s = new Scenario(h, mode, clip, gl);
            s.Play(tag, clip.Width, clip.Height);
        }

        private void Play(string tag, int width, int height)
        {
            IntCb onError = (code, u) => Log.Line(tag + " cb error " + code + " (" + ErrorName(code) + ")");
            BufferCb onBuffer = (type, status, u) => { if (status == 0) Log.Line(tag + " cb buffer underrun type=" + type); };
            VoidCb onEos = u => { Log.Line(tag + " cb eos at " + clock.ElapsedMilliseconds + "ms"); eos.Set(); };
            VoidCb onConflict = u => Log.Line(tag + " cb resource conflicted");
            IntCb onReady = (type, u) => { Log.Line(tag + " cb ready_to_prepare type=" + type); if (type == Es.StreamVideo) readyToPrepare.Set(); else audioReady.Set(); };
            BoolCb onPrepared = (ok, u) => { Log.Line(tag + " cb prepare_async_done ok=" + ok + " at " + clock.ElapsedMilliseconds + "ms"); prepareOk = ok; prepared.Set(); };
            VoidCb onFirst = u => Log.Line(tag + " cb first_video_decoding_done at " + clock.ElapsedMilliseconds + "ms");
            DecodedCb onDecoded = (p, u) => OnDecoded(tag, p);
            DroppedCb onDropped = (c, u) => Log.Line(tag + " cb frame dropped count=" + c + " at " + clock.ElapsedMilliseconds + "ms");
            lock (Keep) { Keep.Add(onDropped); Keep.Add(onError); Keep.Add(onBuffer); Keep.Add(onEos); Keep.Add(onConflict); Keep.Add(onReady); Keep.Add(onPrepared); Keep.Add(onFirst); Keep.Add(onDecoded); }

            Log.Line(tag + " set_error_cb -> " + Es.esplusplayer_set_error_cb(h, onError, IntPtr.Zero));
            Log.Line(tag + " set_buffer_status_cb -> " + Es.esplusplayer_set_buffer_status_cb(h, onBuffer, IntPtr.Zero));
            Log.Line(tag + " set_eos_cb -> " + Es.esplusplayer_set_eos_cb(h, onEos, IntPtr.Zero));
            Log.Line(tag + " set_resource_conflicted_cb -> " + Es.esplusplayer_set_resource_conflicted_cb(h, onConflict, IntPtr.Zero));
            Log.Line(tag + " set_ready_to_prepare_cb -> " + Es.esplusplayer_set_ready_to_prepare_cb(h, onReady, IntPtr.Zero));
            Log.Line(tag + " set_prepare_async_done_cb -> " + Es.esplusplayer_set_prepare_async_done_cb(h, onPrepared, IntPtr.Zero));
            Log.Line(tag + " set_first_video_decoding_done_cb -> " + Es.esplusplayer_set_first_video_decoding_done_cb(h, onFirst, IntPtr.Zero));
            Log.Line(tag + " set_media_packet_video_decoded_cb -> " + Es.esplusplayer_set_media_packet_video_decoded_cb(h, onDecoded, IntPtr.Zero));

            Log.Line(tag + " set_video_frame_dropped_cb -> " + Es.esplusplayer_set_video_frame_dropped_cb(h, onDropped, IntPtr.Zero));
            if (knobs.CodecType >= 0)
            {
                int r = Es.esplusplayer_set_video_codec_type(h, knobs.CodecType);
                Log.Line(tag + " set_video_codec_type(" + knobs.CodecType + ") -> " + r + " (" + ErrorName(r) + ")");
            }
            Log.Line(tag + " open -> " + Es.esplusplayer_open(h) + " state=" + Es.esplusplayer_get_state(h));
            if (mode != 0)
            {
                int r = Es.esplusplayer_set_video_frame_buffer_type(h, mode);
                Log.Line(tag + " set_video_frame_buffer_type(" + mode + ") -> " + r + " (" + ErrorName(r) + ")");
            }
            if (knobs.ScaleW > 0)
            {
                int r = Es.esplusplayer_set_video_frame_buffer_scale_resolution(h, knobs.ScaleW, knobs.ScaleH);
                Log.Line(tag + " set_video_frame_buffer_scale_resolution(" + knobs.ScaleW + "x" + knobs.ScaleH + ") -> " + r + " (" + ErrorName(r) + ")");
            }
            if (knobs.Fps > 0)
            {
                int r = Es.esplusplayer_set_decoded_video_frame_rate(h, new Rational { Num = knobs.Fps, Den = 1 });
                Log.Line(tag + " set_decoded_video_frame_rate(" + knobs.Fps + ") -> " + r + " (" + ErrorName(r) + ")");
            }
            if (knobs.LowLatency >= 0)
            {
                int r = Es.esplusplayer_set_low_latency_mode(h, knobs.LowLatency);
                Log.Line(tag + " set_low_latency_mode(0x" + knobs.LowLatency.ToString("x") + ") -> " + r + " (" + ErrorName(r) + ")");
            }
            if (knobs.Overlay && Window != null)
            {
                int dm = Es.esplusplayer_set_display_mode(h, 0);
                int d = Es.esplusplayer_set_ecore_display(h, 1, Window.Window, 0, 0, Window.Width, Window.Height);
                int dv = Es.esplusplayer_set_display_visible(h, true);
                Log.Line(tag + " overlay: set_display_mode(letterbox) -> " + dm + ", set_ecore_display(OVERLAY) -> " + d + " (" + ErrorName(d) + "), set_display_visible -> " + dv);
                gl.StartPaint();
            }
            else
            {
                int d = Es.esplusplayer_set_display(h, Es.DisplayNone, IntPtr.Zero);
                Log.Line(tag + " set_display(NONE) -> " + d + " (" + ErrorName(d) + ")");
            }

            var info = new VideoStreamInfo
            {
                Mime = clip.Mime,
                Width = (uint)width,
                Height = (uint)height,
                MaxWidth = (uint)Math.Max(1920, width),
                MaxHeight = (uint)Math.Max(1080, height),
                FpsNum = 30,
                FpsDen = 1,
            };
            int vi = Es.esplusplayer_set_video_stream_info(h, ref info);
            Log.Line(tag + " set_video_stream_info -> " + vi + " (" + ErrorName(vi) + ")");

            Thread audioFeeder = null;
            if (knobs.AudioMime >= 0)
            {
                var ai = new AudioStreamInfo { Mime = knobs.AudioMime, Channels = 2, SampleRate = 48000, Bitrate = 1536000 };
                int ar = Es.esplusplayer_set_audio_stream_info(h, ref ai);
                Log.Line(tag + " set_audio_stream_info(mime " + knobs.AudioMime + ") -> " + ar + " (" + ErrorName(ar) + ")");
                audioFeeder = new Thread(() => FeedPcm(tag)) { IsBackground = true, Name = "pcm" };
                audioFeeder.Start();
            }

            int pa = Es.esplusplayer_prepare_async(h);
            Log.Line(tag + " prepare_async -> " + pa + " (" + ErrorName(pa) + ") state=" + Es.esplusplayer_get_state(h));

            var feeder = new Thread(() => Feed(tag)) { IsBackground = true, Name = "feed" };
            feeder.Start();

            if (!prepared.Wait(10000))
            {
                Log.Line(tag + " FAIL prepare_async_done never came");
            }
            else if (prepareOk)
            {
                startMs = clock.ElapsedMilliseconds;
                if (knobs.NoStart)
                {
                    Thread.Sleep(3000);
                }
                else
                {
                    int st = Es.esplusplayer_start(h);
                    if (knobs.Offset != 0)
                    {
                        int ro = Es.esplusplayer_set_render_time_offset(h, 1, knobs.Offset);
                        Log.Line(tag + " set_render_time_offset(" + knobs.Offset + ") after start -> " + ro + " (" + ErrorName(ro) + ")");
                    }
                    Log.Line(tag + " start -> " + st + " (" + ErrorName(st) + ") state=" + Es.esplusplayer_get_state(h));
                    if (knobs.Rate > 0)
                    {
                        int rr = Es.esplusplayer_set_playback_rate(h, knobs.Rate, true);
                        Log.Line(tag + " set_playback_rate(" + knobs.Rate + ") -> " + rr + " (" + ErrorName(rr) + ")");
                    }
                    if (knobs.Overlay)
                    {
                        var watch = Stopwatch.StartNew();
                        while (!eos.IsSet && watch.ElapsedMilliseconds < 70000)
                        {
                            eos.Wait(2000);
                            Es.esplusplayer_get_playing_time(h, out ulong now);
                            Log.Line(tag + " playing time " + now + "ms at " + clock.ElapsedMilliseconds + "ms");
                        }
                        gl.StopPaint();
                    }
                    else
                    {
                        eos.Wait(knobs.Hold ? 5000 : 15000);
                    }
                }
                Es.esplusplayer_get_playing_time(h, out ulong pos);
                Log.Line(tag + " position " + pos + "ms");
            }

            stopFeeding = true;
            feeder.Join(2000);
            audioFeeder?.Join(2000);
            string glSummary = gl.Ready ? gl.Drain(tag, 3000) : "no gl";
            lock (held)
            {
                foreach (IntPtr hp in held) Es.esplusplayer_decoded_buffer_destroy(h, hp);
                held.Clear();
            }
            string result = knobs + " decoded=" + decoded + "/" + units.Count + " first=" + (firstDecodedMs - startMs) + "ms last=" + (lastDecodedMs - startMs) + "ms after start, eos=" + eos.IsSet + " " + glSummary;
            Log.Line(tag + " RESULT " + result);
            lock (Summary) Summary.Add(tag + " " + result);
            Log.Line(tag + " stop -> " + Es.esplusplayer_stop(h));
            Log.Line(tag + " close -> " + Es.esplusplayer_close(h));
            Log.Line(tag + " destroy -> " + Es.esplusplayer_destroy(h));
        }

        private void Feed(string tag)
        {
            var sw = Stopwatch.StartNew();
            while (!readyToPrepare.IsSet && !prepared.IsSet && sw.ElapsedMilliseconds < 10000) Thread.Sleep(2);
            if (!readyToPrepare.IsSet && !prepared.IsSet)
            {
                Log.Line(tag + " FAIL neither ready_to_prepare nor prepare_async_done came");
                return;
            }
            Log.Line(tag + " feeding after " + (readyToPrepare.IsSet ? "ready_to_prepare" : "prepare_async_done"));
            int full = 0;
            int total = units.Count * Math.Max(1, knobs.Loops);
            for (int i = 0; i < total && !stopFeeding; i++)
            {
                byte[] unit = units[i % units.Count];
                GCHandle pin = GCHandle.Alloc(unit, GCHandleType.Pinned);
                try
                {
                    var pkt = new EsPacket
                    {
                        Type = Es.StreamVideo,
                        Buffer = pin.AddrOfPinnedObject(),
                        BufferSize = (uint)unit.Length,
                        Pts = (ulong)(i * 1000 / 30),
                        Duration = 33,
                    };
                    while (!stopFeeding)
                    {
                        int r = Es.esplusplayer_submit_packet(h, ref pkt);
                        if (r == Es.SubmitSuccess) break;
                        if (r == Es.SubmitFull || r == Es.SubmitNotPrepared)
                        {
                            full++;
                            Thread.Sleep(5);
                            continue;
                        }
                        Log.Line(tag + " submit unit " + i + " -> " + r + "; stop feeding");
                        return;
                    }
                }
                finally
                {
                    pin.Free();
                }
                if (i < 2) Log.Line(tag + " submitted unit " + i + " (" + unit.Length + " bytes)");
            }
            Log.Line(tag + " fed " + units.Count + " units, waited on full/not_prepared " + full + " times; submit_eos -> " + Es.esplusplayer_submit_eos_packet(h, Es.StreamVideo));
        }

        private void FeedPcm(string tag)
        {
            var sw = Stopwatch.StartNew();
            while (!audioReady.IsSet && !prepared.IsSet && sw.ElapsedMilliseconds < 10000) Thread.Sleep(2);
            Log.Line(tag + " pcm feeding after " + (audioReady.IsSet ? "ready_to_prepare" : prepared.IsSet ? "prepare_async_done" : "timeout"));
            const int Frames = 1024;
            var buf = new byte[Frames * 4];
            long sample = 0;
            long end = (long)units.Count * Math.Max(1, knobs.Loops) * 48000 / 30;
            int full = 0, sent = 0;
            GCHandle pin = GCHandle.Alloc(buf, GCHandleType.Pinned);
            try
            {
                while (!stopFeeding && sample < end)
                {
                    for (int n = 0; n < Frames; n++)
                    {
                        long t = sample + n;
                        bool beep = t % 48000 < 4800;
                        short v = beep ? (short)(Math.Sin(2 * Math.PI * 1000 * t / 48000.0) * 8000) : (short)0;
                        buf[n * 4] = (byte)v; buf[n * 4 + 1] = (byte)(v >> 8);
                        buf[n * 4 + 2] = (byte)v; buf[n * 4 + 3] = (byte)(v >> 8);
                    }
                    var pkt = new EsPacket
                    {
                        Type = Es.StreamAudio,
                        Buffer = pin.AddrOfPinnedObject(),
                        BufferSize = (uint)buf.Length,
                        Pts = (ulong)(sample * 1000 / 48000),
                        Duration = (ulong)(Frames * 1000 / 48000),
                    };
                    while (!stopFeeding)
                    {
                        int r = Es.esplusplayer_submit_packet(h, ref pkt);
                        if (r == Es.SubmitSuccess) break;
                        if (r == Es.SubmitFull || r == Es.SubmitNotPrepared) { full++; Thread.Sleep(5); continue; }
                        Log.Line(tag + " pcm submit " + sent + " -> " + r + "; stop");
                        return;
                    }
                    sent++;
                    sample += Frames;
                }
            }
            finally
            {
                pin.Free();
            }
            Log.Line(tag + " pcm fed " + sent + " packets, full waits " + full + "; eos -> " + Es.esplusplayer_submit_eos_packet(h, Es.StreamAudio));
        }

        private void OnDecoded(string tag, IntPtr p)
        {
            int n = Interlocked.Increment(ref decoded);
            if (n == 1) Log.Line(tag + " decoded cb entered p=0x" + p.ToString("x") + (p != IntPtr.Zero ? " raw " + BitConverter.ToString(Raw(p, 24)) : ""));
            long now = clock.ElapsedMilliseconds;
            if (n == 1) firstDecodedMs = now;
            lastDecodedMs = now;
            bool detail = n == 1 || n % 60 == 0;
            try
            {
                if (p == IntPtr.Zero)
                {
                    Log.Line(tag + " decoded #" + n + " null packet");
                    return;
                }
                DecodedPacket pkt = Marshal.PtrToStructure<DecodedPacket>(p);
                if (detail)
                {
                    string line = tag + " decoded #" + n + " pts=" + pkt.Pts + " dur=" + pkt.Duration + " surface=0x" + pkt.Surface.ToString("x") + " private=0x" + pkt.Private.ToString("x");
                    if (pkt.Surface != IntPtr.Zero)
                    {
                        int gi = Tbm.GetInfo(pkt.Surface, out TbmInfo info);
                        line += " get_info=" + gi + " " + Describe(info);
                    }
                    Log.Line(line);
                }
                if (knobs.Hold)
                {
                    lock (held) held.Add(p);
                    p = IntPtr.Zero;
                    return;
                }
                if (knobs.Bare)
                {
                    Log.Line(tag + " pts " + pkt.Pts);
                    return;
                }
                if (gl.Ready && pkt.Surface != IntPtr.Zero)
                {
                    gl.Submit(tag, n, h, p, pkt.Surface);
                    p = IntPtr.Zero;
                    return;
                }
                if (pkt.Surface != IntPtr.Zero && (n <= 3 || n % 30 == 0))
                {
                    int m = Tbm.Map(pkt.Surface, out TbmInfo mi);
                    if (m == 0)
                    {
                        Interlocked.Increment(ref mapped);
                        Log.Line(tag + " decoded #" + n + " map ok " + Describe(mi) + " y-sum=" + Checksum(mi.P0) + " uv-sum=" + Checksum(mi.P1));
                        Tbm.tbm_surface_unmap(pkt.Surface);
                    }
                    else
                    {
                        Log.Line(tag + " decoded #" + n + " map -> " + m);
                    }
                }
            }
            catch (Exception e)
            {
                Log.Line(tag + " decoded #" + n + " exception " + e.GetType().Name + ": " + e.Message);
            }
            finally
            {
                if (p != IntPtr.Zero)
                {
                    int r = Es.esplusplayer_decoded_buffer_destroy(h, p);
                    if (n <= 3 || r != 0) Log.Line(tag + " decoded #" + n + " buffer_destroy -> " + r);
                }
            }
        }

        private static byte[] Raw(IntPtr p, int len)
        {
            var b = new byte[len];
            Marshal.Copy(p, b, 0, len);
            return b;
        }

        private static string Describe(TbmInfo i)
        {
            return i.Width + "x" + i.Height + " fmt=" + FourCC(i.Format) + " bpp=" + i.Bpp + " size=" + i.Size + " planes=" + i.NumPlanes
                + " p0[stride=" + i.P0.Stride + " size=" + i.P0.Size + " off=" + i.P0.Offset + "]"
                + " p1[stride=" + i.P1.Stride + " size=" + i.P1.Size + " off=" + i.P1.Offset + "]";
        }

        private static string Checksum(TbmPlane plane)
        {
            if (plane.Ptr == IntPtr.Zero || plane.Size == 0) return "-";
            int len = (int)Math.Min(plane.Size, 65536u);
            var buf = new byte[len];
            Marshal.Copy(plane.Ptr, buf, 0, len);
            long sum = 0;
            int distinct = 0;
            var seen = new bool[256];
            foreach (byte b in buf)
            {
                sum += b;
                if (!seen[b]) { seen[b] = true; distinct++; }
            }
            return sum + "/" + len + " distinct=" + distinct;
        }

        private static string FourCC(uint f)
        {
            var c = new char[4];
            for (int i = 0; i < 4; i++)
            {
                byte b = (byte)(f >> (8 * i));
                c[i] = b >= 32 && b < 127 ? (char)b : '?';
            }
            return new string(c) + "(0x" + f.ToString("x") + ")";
        }

        private static string ModeName(int mode)
        {
            switch (mode)
            {
                case 0: return "none";
                case 1: return "copy";
                case 2: return "reference";
                case 3: return "scale";
                default: return mode.ToString(CultureInfo.InvariantCulture);
            }
        }

        public static string ErrorName(int code)
        {
            switch (code)
            {
                case 0: return "none";
                case 1: return "true";
                case -12: return "out_of_memory";
                case -13: return "permission_denied";
                case -22: return "invalid_parameter";
                case -38: return "invalid_operation";
                case -26476510: return "invalid_state";
                case -26476500: return "resource_limit";
                case -26476497: return "not_supported_video_codec";
                case -26472440: return "not_supported_format";
                case -26472439: return "unknown";
                default: return "?";
            }
        }
    }

    internal static class Clip
    {
        public static List<int> Starts(byte[] data, bool hevc)
        {
            var starts = new List<int>();
            for (int i = 0; i + 3 < data.Length; i++)
            {
                if (data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 && (hevc ? ((data[i + 3] >> 1) & 0x3f) == 35 : (data[i + 3] & 0x1f) == 9))
                {
                    starts.Add(i > 0 && data[i - 1] == 0 ? i - 1 : i);
                }
            }
            return starts;
        }

        public static List<byte[]> AccessUnits(byte[] data, bool hevc)
        {
            var starts = Starts(data, hevc);
            var units = new List<byte[]>();
            for (int k = 0; k < starts.Count; k++)
            {
                int end = k + 1 < starts.Count ? starts[k + 1] : data.Length;
                var unit = new byte[end - starts[k]];
                Array.Copy(data, starts[k], unit, 0, unit.Length);
                units.Add(unit);
            }
            return units;
        }
    }

    internal class App : CoreUIApplication
    {
        protected override void OnCreate()
        {
            base.OnCreate();
            string res = DirectoryInfo.Resource;
            Log.Open(res, DirectoryInfo.Data);
            Log.Line("start; runtime " + Environment.Version + "; pointer " + IntPtr.Size * 8 + " bit");
            WlWindow window = WlWindow.Create();
            Log.Line("window " + (window != null ? "ready" : "unavailable, using pbuffer"));
            string data = DirectoryInfo.Data;
            new Thread(() => Probe(res, data, window)) { IsBackground = true, Name = "probe" }.Start();
        }

        private static ClipSpec Load(string res, string name, string file, int mime, bool hevc, int w, int h, int colorSpace)
        {
            string path = Path.Combine(res, file);
            var clip = new ClipSpec { Name = name, File = file, Mime = mime, Hevc = hevc, Width = w, Height = h, ColorSpace = colorSpace };
            clip.Units = File.Exists(path) ? Clip.AccessUnits(File.ReadAllBytes(path), hevc) : new List<byte[]>();
            Log.Line("clip " + name + " " + clip.Units.Count + " access units");
            return clip;
        }

        private void Probe(string res, string data, WlWindow window)
        {
            try
            {
                string runFile = Path.Combine(data, "run.txt");
                if (File.Exists(runFile) && File.ReadAllText(runFile).Trim() == "v4l")
                {
                    V4l.Probe();
                    return;
                }
                if (File.Exists(runFile) && File.ReadAllText(runFile).StartsWith("x "))
                {
                    string[] cmd = File.ReadAllText(runFile).Substring(2).Trim().Split(new[] { ' ' }, 2);
                    Tool.Run(res, data, cmd[0], cmd.Length > 1 ? cmd[1] : "");
                    return;
                }
                Log.Line("sizes lib packet=" + Es.get_size_of_esplusplayer_es_packet() + " ours=" + Marshal.SizeOf<EsPacket>()
                    + "; lib video_info=" + Es.get_size_of_esplusplayer_video_stream_info() + " ours=" + Marshal.SizeOf<VideoStreamInfo>()
                    + "; decoded_packet ours=" + Marshal.SizeOf<DecodedPacket>() + "; tbm_info ours=" + Marshal.SizeOf<TbmInfo>());
                if (Es.get_size_of_esplusplayer_es_packet() != Marshal.SizeOf<EsPacket>() || Es.get_size_of_esplusplayer_video_stream_info() != Marshal.SizeOf<VideoStreamInfo>())
                {
                    Log.Line("FAIL layout mismatch; nothing submitted");
                    return;
                }
                var h264 = Load(res, "h264-720p", "h264_720.h264", Es.MimeH264, false, 1280, 720, Egl.ItuRec709);
                var h264uhd = Load(res, "h264-2160p", "h264_2160.h264", Es.MimeH264, false, 3840, 2160, Egl.ItuRec709);
                var h264hi10 = Load(res, "h264hi10-1080p", "h264_10_1080.h264", Es.MimeH264, false, 1920, 1080, Egl.ItuRec709);
                var h264fhd = Load(res, "h264-1080p", "h264_1080.h264", Es.MimeH264, false, 1920, 1080, Egl.ItuRec709);
                var hevcNob = Load(res, "hevc-nob-2160p", "hevc_nob_2160.h265", Es.MimeHevc, true, 3840, 2160, Egl.ItuRec709);
                var hevcHd = Load(res, "hevc-720p", "hevc_720.h265", Es.MimeHevc, true, 1280, 720, Egl.ItuRec709);
                var hevc = Load(res, "hevc-1080p", "hevc_1080.h265", Es.MimeHevc, true, 1920, 1080, Egl.ItuRec709);
                var hevc10 = Load(res, "hevc10-1080p", "hevc10_1080.h265", Es.MimeHevc, true, 1920, 1080, Egl.ItuRec2020);
                var hevcUhd = Load(res, "hevc-2160p", "hevc_2160.h265", Es.MimeHevc, true, 3840, 2160, Egl.ItuRec709);
                var hevc10Uhd = Load(res, "hevc10-2160p", "hevc10_2160.h265", Es.MimeHevc, true, 3840, 2160, Egl.ItuRec2020);

                Scenario.Window = window;
                var gl = new GlSink(window);
                gl.Start();
                Log.Line("gl sink ready=" + gl.Ready + " tizen native import=" + gl.HasTizenNative);
                if (File.Exists(runFile) && File.ReadAllText(runFile).StartsWith("mpv"))
                {
                    Mpv.Run(res, data, File.ReadAllText(runFile).Trim().Substring(3).Trim(), window, gl);
                    return;
                }
                if (File.Exists(runFile) && File.ReadAllText(runFile).StartsWith("mfc "))
                {
                    foreach (string line in File.ReadAllText(runFile).Substring(4).Split(';'))
                        Mfc.Run(res, data, line.Trim(), gl);
                    Log.Line("mfc all done");
                    return;
                }

                if (File.Exists(Path.Combine(res, "experiment.txt")))
                {
                    var plan = new List<Tuple<ClipSpec, Knobs>>
                    {
                        Tuple.Create(hevc, new Knobs { Mode = 1, LowLatency = 0x100 }),
                        Tuple.Create(hevc, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevc, new Knobs { Mode = 1 }),
                        Tuple.Create(hevc10, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(h264uhd, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevcUhd, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevc10Uhd, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(h264, new Knobs { Mode = 1, LowLatency = 0x100 }),
                        Tuple.Create(h264uhd, new Knobs { Mode = 1, LowLatency = 0x100 }),
                        Tuple.Create(hevc10Uhd, new Knobs { Mode = 1, LowLatency = 0x100 }),
                        Tuple.Create(h264fhd, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevcHd, new Knobs { Mode = 1, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevc, new Knobs { Mode = 3, ScaleW = 1920, ScaleH = 1080, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevc10Uhd, new Knobs { Mode = 3, ScaleW = 1920, ScaleH = 1080, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevcUhd, new Knobs { Mode = 3, ScaleW = 3840, ScaleH = 2160, LowLatency = 0x100, Hold = true }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, LowLatency = 0x100 }),
                        Tuple.Create(h264fhd, new Knobs { Mode = 1 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true }),
                        Tuple.Create(hevcUhd, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true }),
                        Tuple.Create(hevc10Uhd, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true }),
                        Tuple.Create(h264uhd, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true }),
                        Tuple.Create(hevcNob, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true }),
                        Tuple.Create(hevcNob, new Knobs { Mode = 2, LowLatency = 0x100 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true, Fps = 240 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, Bare = true, Offset = 3000 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, Bare = true, Offset = -3000 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, LowLatency = 0x100, Bare = true, Offset = 3000 }),
                        Tuple.Create(hevc, new Knobs { Mode = 2, Bare = true, CodecType = 2 }),
                        Tuple.Create(hevc, new Knobs { Mode = 1, CodecType = 2 }),
                        Tuple.Create(h264fhd, new Knobs { Mode = 0, Overlay = true, Loops = 5 }),
                        Tuple.Create(hevc10Uhd, new Knobs { Mode = 0, Overlay = true, Loops = 10 }),
                        Tuple.Create(h264fhd, new Knobs { Mode = 0, Overlay = true, Loops = 5, AudioMime = 8 }),
                    };
                    string pick = Path.Combine(data, "run.txt");
                    string picked = File.Exists(pick) ? File.ReadAllText(pick).Trim() : "7";
                    if (picked.StartsWith("trace "))
                    {
                        picked = picked.Substring(6).Trim();
                        Trace.Install(res, data);
                    }
                    var indices = File.Exists(pick)
                        ? Array.ConvertAll(picked.Split(','), x => int.Parse(x, CultureInfo.InvariantCulture))
                        : new[] { 7 };
                    Log.Line("experiment runs " + string.Join(",", indices));
                    foreach (int i in indices)
                    {
                        var item = plan[i];
                        Log.Line("run #" + i + " " + item.Item1.Name + " " + item.Item2);
                        Scenario.Knobs = item.Item2;
                        Scenario.Run(item.Item1, item.Item2.Mode, Import.DmaBuf, gl);
                        Thread.Sleep(500);
                    }
                    Log.Line("SUMMARY");
                    foreach (string line in Scenario.Summary) Log.Line("  " + line);
                    Log.Line("done");
                    return;
                }

                var runs = new List<Tuple<ClipSpec, int, Import>>();
                if (gl.HasTizenNative)
                {
                    runs.Add(Tuple.Create(h264, 2, Import.TizenNative));
                    runs.Add(Tuple.Create(hevc10Uhd, 2, Import.TizenNative));
                }
                runs.Add(Tuple.Create(h264hi10, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(h264hi10, 1, Import.DmaBuf));
                runs.Add(Tuple.Create(h264, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(h264, 1, Import.DmaBuf));
                runs.Add(Tuple.Create(hevc, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(hevc10, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(h264uhd, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(hevcUhd, 2, Import.DmaBuf));
                runs.Add(Tuple.Create(hevc10Uhd, 2, Import.DmaBuf));
                foreach (var run in runs)
                {
                    if (run.Item1.Units.Count == 0) continue;
                    Scenario.Run(run.Item1, run.Item2, run.Item3, gl);
                    Thread.Sleep(500);
                }
                Log.Line("SUMMARY");
                foreach (string line in Scenario.Summary) Log.Line("  " + line);
                Log.Line("done");
            }
            catch (Exception e)
            {
                Log.Line("FAIL " + e.GetType().Name + ": " + e.Message);
            }
        }

        private static void Main(string[] args)
        {
            AppDomain.CurrentDomain.UnhandledException += (s, e) => Log.Line("unhandled " + e.ExceptionObject);
            new App().Run(args);
        }
    }
}
