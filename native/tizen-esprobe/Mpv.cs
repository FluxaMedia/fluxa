using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;

namespace EsProbe
{
    internal static class Mpv
    {
        [StructLayout(LayoutKind.Sequential)]
        private struct RenderParam
        {
            public int Type;
            public IntPtr Data;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct GlInit
        {
            public IntPtr GetProcAddress;
            public IntPtr Ctx;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct Fbo
        {
            public int Id;
            public int W;
            public int H;
            public int InternalFormat;
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate IntPtr ProcAddressFn(IntPtr ctx, [MarshalAs(UnmanagedType.LPStr)] string name);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void UpdateFn(IntPtr ctx);

        private const string Lib = "mpv";
        [DllImport(Lib)] private static extern IntPtr mpv_create();
        [DllImport(Lib)] private static extern int mpv_initialize(IntPtr h);
        [DllImport(Lib)] private static extern int mpv_set_option_string(IntPtr h, string name, string value);
        [DllImport(Lib)] private static extern int mpv_command(IntPtr h, IntPtr[] args);
        [DllImport(Lib)] private static extern IntPtr mpv_wait_event(IntPtr h, double timeout);
        [DllImport(Lib)] private static extern int mpv_request_log_messages(IntPtr h, string level);
        [DllImport(Lib)] private static extern IntPtr mpv_get_property_string(IntPtr h, string name);
        [DllImport(Lib)] private static extern void mpv_free(IntPtr data);
        [DllImport(Lib)] private static extern void mpv_terminate_destroy(IntPtr h);
        [DllImport(Lib)] private static extern IntPtr mpv_error_string(int error);
        [DllImport(Lib)] private static extern int mpv_render_context_create(out IntPtr ctx, IntPtr h, RenderParam[] p);
        [DllImport(Lib)] private static extern void mpv_render_context_set_update_callback(IntPtr ctx, UpdateFn cb, IntPtr data);
        [DllImport(Lib)] private static extern ulong mpv_render_context_update(IntPtr ctx);
        [DllImport(Lib)] private static extern int mpv_render_context_render(IntPtr ctx, RenderParam[] p);
        [DllImport(Lib)] private static extern void mpv_render_context_report_swap(IntPtr ctx);
        [DllImport(Lib)] private static extern void mpv_render_context_free(IntPtr ctx);

        [DllImport("libc.so.6")] private static extern IntPtr setlocale(int category, string locale);
        [DllImport("libc.so.6")] private static extern int setenv(string name, string value, int overwrite);
        [DllImport("libc.so.6")] private static extern int open(string path, int flags, int mode);
        [DllImport("libc.so.6")] private static extern int dup2(int from, int to);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void CrashInstall([MarshalAs(UnmanagedType.LPStr)] string path);

        private static IntPtr lib;

        public static void Run(string res, string data, string args, WlWindow window, GlSink gl)
        {
            string[] parts = args.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
            string file = parts.Length > 0 ? (parts[0].StartsWith("/") || parts[0].Contains("://") ? parts[0] : Path.Combine(data, parts[0])) : Path.Combine(data, "test.mkv");
            int seconds = parts.Length > 1 ? int.Parse(parts[1]) : 30;
            string extra = parts.Length > 2 ? string.Join(" ", parts.Skip(2)) : "";
            if (parts.Length > 0 && parts[0] == "none") { Control(res, data, seconds, extra, gl); return; }

            try
            {
                foreach (string d in new[] { "/opt/usr/share/crash/dump", "/opt/usr/share/crash/report", "/opt/usr/share/crash" })
                    if (Directory.Exists(d)) Log.Line("mpv crash dir " + d + ": " + string.Join(" ", Directory.GetFileSystemEntries(d).Select(Path.GetFileName).Take(20)));
            }
            catch (Exception e)
            {
                Log.Line("mpv crash dir: " + e.Message);
            }
            if (lib == IntPtr.Zero)
            {
                IntPtr crash = NativeLibrary.Load(Path.Combine(res, "libcrash.so"));
                var install = Marshal.GetDelegateForFunctionPointer<CrashInstall>(NativeLibrary.GetExport(crash, "crash_install"));
                string crashFile = Path.Combine(data, "crash.txt");
                if (File.Exists(crashFile)) Log.Line("mpv previous crash: " + File.ReadAllText(crashFile).Replace('\n', '|'));
                File.Delete(crashFile);
                install(crashFile);
                lib = NativeLibrary.Load(Path.Combine(res, "libmpv.so"));
                NativeLibrary.SetDllImportResolver(typeof(Mpv).Assembly, (name, asm, path) => name == Lib ? lib : IntPtr.Zero);
            }

            string config = Path.Combine(data, "mpv");
            Directory.CreateDirectory(config);
            PickFont(config);

            setlocale(1, "C");
            string errFile = Path.Combine(data, "mpv-stderr.txt");
            int fd = open(errFile, 0x241, 0x1a4);
            if (fd >= 0) dup2(fd, 2);
            Mem("before create");
            IntPtr h = mpv_create();
            if (h == IntPtr.Zero)
            {
                Thread.Sleep(200);
                Log.Line("mpv create failed; stderr: " + (File.Exists(errFile) ? File.ReadAllText(errFile).Replace('\n', '|') : "none"));
                return;
            }
            Log.Line("mpv create -> 0x" + h.ToString("x"));
            Set(h, "config", "yes");
            Set(h, "config-dir", config);
            Set(h, "wid", window.Window.ToInt64().ToString());
            Set(h, "vo", "libmpv");
            Set(h, "ao", "esplus");
            Set(h, "vd-queue-enable", "yes");
            Set(h, "vd-queue-max-secs", "2");
            Set(h, "gapless-audio", "no");
            Set(h, "hr-seek", "no");
            Set(h, "osd-level", "3");
            Set(h, "osd-duration", "100000");
            Set(h, "sub-font-provider", "none");
            string renderer = "gpu";
            foreach (string kv in extra.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries))
            {
                int eq = kv.IndexOf('=');
                if (kv.StartsWith("renderer=")) renderer = kv.Substring(9);
                else if (eq > 0 && kv.StartsWith("env.")) setenv(kv.Substring(4, eq - 4), kv.Substring(eq + 1), 1);
                else if (eq > 0) Set(h, kv.Substring(0, eq), kv.Substring(eq + 1));
            }
            mpv_request_log_messages(h, "v");
            Log.Line("mpv initialize -> " + mpv_initialize(h));

            var done = new ManualResetEventSlim(false);
            var update = new AutoResetEvent(false);
            UpdateFn onUpdate = u => update.Set();
            ProcAddressFn proc = (c, name) => Egl.eglGetProcAddress(name);
            string stage = "init";
            new Thread(() =>
            {
                var w = Stopwatch.StartNew();
                foreach (string cg in new[] { "/sys/fs/cgroup/memory/memory.limit_in_bytes", "/proc/self/cgroup", "/proc/self/oom_score_adj" })
                {
                    try { Log.Line("mpv mem " + cg + ": " + File.ReadAllText(cg).Replace('\n', ' ')); } catch (Exception e) { Log.Line("mpv mem " + cg + ": " + e.Message); }
                }
                while (!done.IsSet)
                {
                    Thread.Sleep(200);
                    string rss = File.ReadAllLines("/proc/self/status").FirstOrDefault(l => l.StartsWith("VmRSS")) ?? "";
                    Log.Line("mpv alive " + w.ElapsedMilliseconds + "ms gl=" + Volatile.Read(ref stage) + " " + rss.Replace("\t", " "));
                }
            }) { IsBackground = true, Name = "mpv-alive" }.Start();
            var events = new Thread(() => Events(h, done)) { IsBackground = true, Name = "mpv-events" };
            events.Start();

            gl.Invoke(() =>
            {
                var initParams = new GlInit { GetProcAddress = Marshal.GetFunctionPointerForDelegate(proc) };
                GCHandle initPin = GCHandle.Alloc(initParams, GCHandleType.Pinned);
                IntPtr api = Marshal.StringToHGlobalAnsi("opengl");
                IntPtr ctx;
                IntPtr backend = Marshal.StringToHGlobalAnsi(renderer);
                int r = mpv_render_context_create(out ctx, h, new[]
                {
                    new RenderParam { Type = 1, Data = api },
                    new RenderParam { Type = 2, Data = initPin.AddrOfPinnedObject() },
                    new RenderParam { Type = 27, Data = backend },
                    new RenderParam(),
                });
                Marshal.FreeHGlobal(backend);
                Log.Line("mpv renderer " + renderer);
                initPin.Free();
                Marshal.FreeHGlobal(api);
                Log.Line("mpv render_context_create -> " + r + " " + Err(r));
                if (r < 0) { done.Set(); return; }
                mpv_render_context_set_update_callback(ctx, onUpdate, IntPtr.Zero);

                Command(h, "loadfile", file);

                var fbo = new Fbo { Id = 0, W = window.Width, H = window.Height };
                GCHandle fboPin = GCHandle.Alloc(fbo, GCHandleType.Pinned);
                GCHandle flip = GCHandle.Alloc(1, GCHandleType.Pinned);
                var renderParams = new[]
                {
                    new RenderParam { Type = 3, Data = fboPin.AddrOfPinnedObject() },
                    new RenderParam { Type = 4, Data = flip.AddrOfPinnedObject() },
                    new RenderParam(),
                };
                var clock = Stopwatch.StartNew();
                long frames = 0, lastStat = 0;
                long beat = 0;
                while (!done.IsSet && clock.ElapsedMilliseconds < seconds * 1000L)
                {
                    update.WaitOne(100);
                    if (clock.ElapsedMilliseconds - beat >= 2000)
                    {
                        beat = clock.ElapsedMilliseconds;
                        Log.Line("mpv gl heartbeat " + beat + "ms frames=" + frames);
                    }
                    Volatile.Write(ref stage, "update");
                    ulong flags = mpv_render_context_update(ctx);
                    Volatile.Write(ref stage, "idle");
                    if ((flags & 1) == 0) continue;
                    Volatile.Write(ref stage, "render#" + frames);
                    mpv_render_context_render(ctx, renderParams);
                    Volatile.Write(ref stage, "swap#" + frames);
                    gl.Swap();
                    Volatile.Write(ref stage, "report#" + frames);
                    mpv_render_context_report_swap(ctx);
                    Volatile.Write(ref stage, "idle");
                    frames++;
                    if (clock.ElapsedMilliseconds - lastStat >= 2000)
                    {
                        lastStat = clock.ElapsedMilliseconds;
                        Log.Line("mpv rendered " + frames + " frames, time-pos=" + Prop(h, "time-pos") + " sub-text=" + Prop(h, "sub-text") + " decoder=" + Prop(h, "video-codec") + " hwdec=" + Prop(h, "hwdec-current") + " ao=" + Prop(h, "current-ao") + " avsync=" + Prop(h, "avsync") + " sub-start=" + Prop(h, "sub-start") + " sub-end=" + Prop(h, "sub-end") + " drop=" + Prop(h, "frame-drop-count") + " decoder-drop=" + Prop(h, "decoder-frame-drop-count") + " delayed=" + Prop(h, "vo-delayed-frame-count") + " mistimed=" + Prop(h, "mistimed-frame-count") + " fps=" + Prop(h, "estimated-vf-fps"));
                    }
                }
                Log.Line("mpv render loop end after " + clock.ElapsedMilliseconds + "ms, " + frames + " frames");
                Mem("playing");
                var step = Stopwatch.StartNew();
                Command(h, "stop");
                Log.Line("mpv shutdown stop returned in " + step.Elapsed.TotalMilliseconds.ToString("F0") + "ms");
                while (!done.IsSet && step.ElapsedMilliseconds < 10000)
                {
                    update.WaitOne(1);
                    if ((mpv_render_context_update(ctx) & 1) == 0) continue;
                    mpv_render_context_render(ctx, renderParams);
                    gl.Swap();
                    mpv_render_context_report_swap(ctx);
                }
                Log.Line("mpv shutdown end-file after " + step.Elapsed.TotalMilliseconds.ToString("F0") + "ms");
                Mem("stopped");
                step.Restart();
                mpv_render_context_free(ctx);
                Log.Line("mpv shutdown render_context_free took " + step.Elapsed.TotalMilliseconds.ToString("F0") + "ms");
                Mem("render context freed");
                fboPin.Free();
                flip.Free();
            });

            var wall = Stopwatch.StartNew();
            while (!done.IsSet && wall.ElapsedMilliseconds < (seconds + 10) * 1000L) Thread.Sleep(100);
            Thread.Sleep(1500);
            var quit = Stopwatch.StartNew();
            Command(h, "quit");
            events.Join();
            Log.Line("mpv shutdown events thread ended after " + quit.Elapsed.TotalMilliseconds.ToString("F0") + "ms");
            mpv_terminate_destroy(h);
            Log.Line("mpv shutdown terminate_destroy took " + quit.Elapsed.TotalMilliseconds.ToString("F0") + "ms");
            Mem("destroyed");
            Thread.Sleep(2000);
            Mem("destroyed +2s");
            Thread.Sleep(8000);
            Mem("destroyed +10s");
            GC.KeepAlive(onUpdate);
            GC.KeepAlive(proc);
            Log.Line("mpv RESULT done");
        }

        private static void Control(string res, string data, int seconds, string extra, GlSink gl)
        {
            IntPtr crash = NativeLibrary.Load(Path.Combine(res, "libcrash.so"));
            var install = Marshal.GetDelegateForFunctionPointer<CrashInstall>(NativeLibrary.GetExport(crash, "crash_install"));
            string crashFile = Path.Combine(data, "crash.txt");
            if (File.Exists(crashFile)) Log.Line("mpv previous crash: " + File.ReadAllText(crashFile).Replace('\n', '|'));
            File.Delete(crashFile);
            install(crashFile);
            int size = extra.StartsWith("ballast=") ? int.Parse(extra.Substring(8)) << 20 : 0;
            IntPtr ballast = size > 0 ? Marshal.AllocHGlobal(size) : IntPtr.Zero;
            for (int at = 0; at < size; at += 4096) Marshal.WriteByte(ballast, at, (byte)(at >> 12));
            Mem("control playing");
            var clock = Stopwatch.StartNew();
            while (clock.ElapsedMilliseconds < seconds * 1000L)
            {
                gl.Invoke(() => gl.Swap());
                Thread.Sleep(40);
            }
            if (size > 0) Marshal.FreeHGlobal(ballast);
            Mem("destroyed");
            for (int tick = 1; tick <= 100; tick++)
            {
                Thread.Sleep(100);
                Mem("destroyed +" + tick * 100 + "ms");
            }
            Log.Line("mpv RESULT done");
        }

        private static void Mem(string at)
        {
            var status = File.ReadAllLines("/proc/self/status")
                .Where(l => l.StartsWith("VmRSS") || l.StartsWith("VmSwap") || l.StartsWith("Threads"));
            Log.Line("mpv shutdown memory " + at + ": " + string.Join(" ", status).Replace("\t", " "));
        }

        private static void Events(IntPtr h, ManualResetEventSlim done)
        {
            while (true)
            {
                IntPtr ev = mpv_wait_event(h, 1);
                int id = Marshal.ReadInt32(ev);
                if (id == 0) continue;
                IntPtr payload = Marshal.ReadIntPtr(ev, 16);
                if (id == 1)
                {
                    done.Set();
                    return;
                }
                if (id == 2)
                {
                    string prefix = Marshal.PtrToStringAnsi(Marshal.ReadIntPtr(payload, 0));
                    string level = Marshal.PtrToStringAnsi(Marshal.ReadIntPtr(payload, 4));
                    string text = Marshal.PtrToStringAnsi(Marshal.ReadIntPtr(payload, 8));
                    Log.Line("mpv [" + prefix + "] " + level + ": " + (text ?? "").TrimEnd('\n'));
                    continue;
                }
                if (id == 7)
                {
                    Log.Line("mpv event end-file reason=" + Marshal.ReadInt32(payload) + " error=" + Err(Marshal.ReadInt32(payload, 4)));
                    done.Set();
                    continue;
                }
                Log.Line("mpv event " + id);
            }
        }

        private static void PickFont(string config)
        {
            string target = Path.Combine(config, "subfont.ttf");
            try
            {
                var fonts = Directory.GetFiles("/usr/share/fonts", "*.ttf", SearchOption.AllDirectories);
                string pick = fonts.FirstOrDefault(f => Path.GetFileName(f) == "SamsungOneUI-400.ttf")
                    ?? fonts.FirstOrDefault(f => Path.GetFileName(f).StartsWith("SamsungOneUI-"));
                if (pick == null) return;
                File.Copy(pick, target, true);
                Log.Line("mpv subfont.ttf <- " + pick);
            }
            catch (Exception e)
            {
                Log.Line("mpv font pick failed: " + e.Message);
            }
        }

        private static void Set(IntPtr h, string name, string value)
        {
            int r = mpv_set_option_string(h, name, value);
            if (r < 0) Log.Line("mpv option " + name + "=" + value + " -> " + Err(r));
        }

        private static void Command(IntPtr h, params string[] args)
        {
            var ptrs = args.Select(a => Marshal.StringToHGlobalAnsi(a)).Concat(new[] { IntPtr.Zero }).ToArray();
            int r = mpv_command(h, ptrs);
            foreach (IntPtr p in ptrs) if (p != IntPtr.Zero) Marshal.FreeHGlobal(p);
            Log.Line("mpv command " + string.Join(" ", args) + " -> " + Err(r));
        }

        private static string Prop(IntPtr h, string name)
        {
            IntPtr v = mpv_get_property_string(h, name);
            if (v == IntPtr.Zero) return "-";
            string s = Marshal.PtrToStringAnsi(v);
            mpv_free(v);
            return s;
        }

        private static string Err(int r)
        {
            return r >= 0 ? "ok" : Marshal.PtrToStringAnsi(mpv_error_string(r));
        }
    }
}
