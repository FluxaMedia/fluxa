using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

namespace EsProbe
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct MfcFrame
    {
        public int Index;
        public int Flags;
        public long PtsUs;
        public int YOffset;
        public int UvOffset;
        public int Width;
        public int Height;
        public int YPitch;
        public int UvPitch;
        public int BitDepth;
        [MarshalAs(UnmanagedType.ByValArray, SizeConst = 24)] public int[] Info;
    }

    internal static class Mfc
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate IntPtr OpenFn(string dev, uint fourcc, int w, int h, int count, int mode);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int HandleFn(IntPtr m);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate IntPtr ErrorFn(IntPtr m);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int FeedFn(IntPtr m, IntPtr data, int len, long ptsUs);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int ReceiveFn(IntPtr m, out MfcFrame f, int timeoutMs);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate int IntArgFn(IntPtr m, int v);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)] private delegate void CloseFn(IntPtr m);

        private static OpenFn open;
        private static HandleFn ok, poolFd;
        private static ErrorFn error;
        private static FeedFn feed;
        private static ReceiveFn receive;
        private static IntArgFn release, eos, bufferFd;
        private static HandleFn count;
        private static CloseFn close;

        private static T Get<T>(IntPtr lib, string name) => Marshal.GetDelegateForFunctionPointer<T>(NativeLibrary.GetExport(lib, name));

        private static void Load(string res, string data)
        {
            if (open != null) return;
            string path = Path.Combine(data, "libmfc.so");
            File.Copy(Path.Combine(res, "libmfc.so"), path, true);
            IntPtr lib = NativeLibrary.Load(path);
            open = Get<OpenFn>(lib, "mfc_open2");
            bufferFd = Get<IntArgFn>(lib, "mfc_buffer_fd");
            count = Get<HandleFn>(lib, "mfc_count");
            ok = Get<HandleFn>(lib, "mfc_ok");
            poolFd = Get<HandleFn>(lib, "mfc_pool_fd");
            error = Get<ErrorFn>(lib, "mfc_error");
            feed = Get<FeedFn>(lib, "mfc_feed");
            receive = Get<ReceiveFn>(lib, "mfc_receive");
            release = Get<IntArgFn>(lib, "mfc_release");
            eos = Get<IntArgFn>(lib, "mfc_eos");
            close = Get<CloseFn>(lib, "mfc_close");
        }

        public static void Run(string res, string data, string args, GlSink gl)
        {
            string[] a = args.Split(' ');
            string dev = a[0];
            bool hevc = a[1] == "hevc";
            string clip = Path.Combine(res, a[2]);
            int w = int.Parse(a[3]), h = int.Parse(a[4]);
            bool useGl = Array.IndexOf(a, "nogl") < 0;
            int eosHow = 0, bufs = 1, mode = 6;
            foreach (var x in a)
            {
                if (x.StartsWith("eos=")) eosHow = int.Parse(x.Substring(4));
                if (x.StartsWith("count=")) bufs = int.Parse(x.Substring(6));
                if (x.StartsWith("mode=")) mode = int.Parse(x.Substring(5));
                if (x.StartsWith("path=")) GlSink.RawPath = x.Substring(5);
            }
            int colour = hevc && a[2].Contains("10") ? Egl.ItuRec2020 : Egl.ItuRec709;
            string tag = "mfc/" + a[2];

            Load(res, data);
            byte[] bytes = File.ReadAllBytes(clip);
            List<int> starts = Clip.Starts(bytes, hevc);
            Log.Line(tag + " " + starts.Count + " units, gl=" + useGl + " eos=" + eosHow + " path=" + GlSink.RawPath);

            IntPtr m = open(dev, hevc ? 0x43564548u : 0x34363248u, w, h, bufs, mode);
            if (ok(m) == 0)
            {
                Log.Line(tag + " RESULT open failed: " + Marshal.PtrToStringAnsi(error(m)));
                return;
            }
            int pool = poolFd(m);
            Log.Line(tag + " open ok pool fd " + pool + " buffers=" + count(m) + " mode=" + mode);

            var clock = Stopwatch.StartNew();
            bool fedAll = false;
            int eosResult = 1;
            var pin = GCHandle.Alloc(bytes, GCHandleType.Pinned);
            var feeder = new Thread(() =>
            {
                IntPtr basePtr = pin.AddrOfPinnedObject();
                int waits = 0;
                for (int i = 0; i < starts.Count; i++)
                {
                    int end = i + 1 < starts.Count ? starts[i + 1] : bytes.Length;
                    long pts = i * 1000000L / 30;
                    int r;
                    while ((r = feed(m, basePtr + starts[i], end - starts[i], pts)) == -11) { waits++; Thread.Sleep(1); }
                    if (r != 0) { Log.Line(tag + " feed " + i + " -> " + r + " " + Marshal.PtrToStringAnsi(error(m))); break; }
                }
                eosResult = eos(m, eosHow);
                Log.Line(tag + " fed all at " + clock.ElapsedMilliseconds + "ms, waits=" + waits + ", eos(" + eosHow + ") -> " + eosResult + (eosResult != 0 ? " " + Marshal.PtrToStringAnsi(error(m)) : ""));
                Volatile.Write(ref fedAll, true);
            }) { IsBackground = true, Name = "mfc-feed" };
            feeder.Start();

            int frames = 0, disorder = 0;
            long lastPts = -1, firstMs = 0, lastMs = 0;
            long idleSince = -1;
            while (true)
            {
                int r = receive(m, out MfcFrame f, 100);
                if (r == 0)
                {
                    frames++;
                    lastMs = clock.ElapsedMilliseconds;
                    if (frames == 1) firstMs = lastMs;
                    if (f.PtsUs < lastPts) disorder++;
                    lastPts = f.PtsUs;
                    idleSince = -1;
                    if (frames <= 2 || frames % 30 == 0)
                        Log.Line(tag + " frame " + frames + " idx=" + f.Index + " pts=" + f.PtsUs / 1000 + "ms " + f.Width + "x" + f.Height + " depth=" + f.BitDepth + " pitch=" + f.YPitch + "/" + f.UvPitch
                            + " off=" + f.YOffset + "/" + f.UvOffset + " flags=0x" + f.Flags.ToString("x") + " at " + lastMs + "ms" + (frames == 1 ? " info=" + string.Join(" ", f.Info) : ""));
                    int idx = f.Index;
                    if (useGl && gl.Ready)
                        gl.SubmitRaw(tag, frames, bufferFd(m, idx), f.Width, f.Height, f.YOffset, f.UvOffset, f.YPitch, f.UvPitch, colour, () => release(m, idx));
                    else
                        release(m, idx);
                    continue;
                }
                if (r != -11) { Log.Line(tag + " receive -> " + r + " " + Marshal.PtrToStringAnsi(error(m))); break; }
                if (Volatile.Read(ref fedAll))
                {
                    if (idleSince < 0) idleSince = clock.ElapsedMilliseconds;
                    else if (clock.ElapsedMilliseconds - idleSince > 2000) break;
                }
            }
            string glSummary = useGl ? gl.Drain(tag, 5000) : "";
            double fps = frames > 1 ? (frames - 1) * 1000.0 / Math.Max(1, lastMs - firstMs) : 0;
            Log.Line(tag + " RESULT frames=" + frames + "/" + starts.Count + " disorder=" + disorder + " first=" + firstMs + "ms last=" + lastMs + "ms fps=" + fps.ToString("0.0") + " eos=" + eosResult + " " + glSummary);
            close(m);
            pin.Free();
        }
    }
}
