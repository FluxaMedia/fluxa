using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace EsProbe
{
    internal static class Egl
    {
        private const string Lib = "libEGL.so.1";

        public const int None = 0x3038;
        public const int SurfaceType = 0x3033;
        public const int PbufferBit = 0x1;
        public const int WindowBit = 0x4;
        public const int RenderableType = 0x3040;
        public const int Es2Bit = 0x4;
        public const int Red = 0x3024;
        public const int Green = 0x3023;
        public const int Blue = 0x3022;
        public const int Alpha = 0x3021;
        public const int Width = 0x3057;
        public const int Height = 0x3056;
        public const int ContextClientVersion = 0x3098;
        public const int Vendor = 0x3053;
        public const int Version = 0x3054;
        public const int Extensions = 0x3055;
        public const uint OpenGlEsApi = 0x30A0;
        public const int ImagePreserved = 0x30D2;
        public const int NativeSurfaceTizen = 0x32A1;
        public const int LinuxDmaBuf = 0x3270;
        public const int DrmFourcc = 0x3271;
        public const int YuvColorSpaceHint = 0x327B;
        public const int SampleRangeHint = 0x327C;
        public const int ItuRec709 = 0x327F;
        public const int ItuRec2020 = 0x3281;
        public const int YuvNarrowRange = 0x3283;

        public static readonly int[] PlaneFd = { 0x3272, 0x3275, 0x3278 };
        public static readonly int[] PlaneOffset = { 0x3273, 0x3276, 0x3279 };
        public static readonly int[] PlanePitch = { 0x3274, 0x3277, 0x327A };

        [DllImport(Lib)] public static extern IntPtr eglGetDisplay(IntPtr id);
        [DllImport(Lib)] public static extern uint eglInitialize(IntPtr d, out int major, out int minor);
        [DllImport(Lib)] public static extern IntPtr eglQueryString(IntPtr d, int name);
        [DllImport(Lib)] public static extern uint eglBindAPI(uint api);
        [DllImport(Lib)] public static extern uint eglChooseConfig(IntPtr d, int[] attribs, IntPtr[] configs, int size, out int num);
        [DllImport(Lib)] public static extern IntPtr eglCreatePbufferSurface(IntPtr d, IntPtr config, int[] attribs);
        [DllImport(Lib)] public static extern IntPtr eglCreateWindowSurface(IntPtr d, IntPtr config, IntPtr window, int[] attribs);
        [DllImport(Lib)] public static extern IntPtr eglCreateContext(IntPtr d, IntPtr config, IntPtr share, int[] attribs);
        [DllImport(Lib)] public static extern uint eglMakeCurrent(IntPtr d, IntPtr draw, IntPtr read, IntPtr ctx);
        [DllImport(Lib)] public static extern uint eglSwapBuffers(IntPtr d, IntPtr surface);
        [DllImport(Lib)] public static extern int eglGetError();
        [DllImport(Lib)] public static extern IntPtr eglGetProcAddress(string name);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        public delegate IntPtr CreateImageKHR(IntPtr d, IntPtr ctx, int target, IntPtr buffer, int[] attribs);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        public delegate uint DestroyImageKHR(IntPtr d, IntPtr image);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        public delegate void ImageTargetTexture2DOES(int target, IntPtr image);

        public static string Str(IntPtr d, int name)
        {
            IntPtr p = eglQueryString(d, name);
            return p == IntPtr.Zero ? "(null)" : Marshal.PtrToStringAnsi(p);
        }
    }

    internal static class Gles
    {
        private const string Lib = "libGLESv2.so.2";

        public const int Texture2D = 0x0DE1;
        public const int TextureExternalOes = 0x8D65;
        public const int Framebuffer = 0x8D40;
        public const int ColorAttachment0 = 0x8CE0;
        public const int FramebufferComplete = 0x8CD5;
        public const int Rgba = 0x1908;
        public const int UnsignedByte = 0x1401;
        public const int Float = 0x1406;
        public const int MinFilter = 0x2801;
        public const int MagFilter = 0x2800;
        public const int WrapS = 0x2802;
        public const int WrapT = 0x2803;
        public const int Linear = 0x2601;
        public const int ClampToEdge = 0x812F;
        public const int VertexShader = 0x8B31;
        public const int FragmentShader = 0x8B30;
        public const int CompileStatus = 0x8B81;
        public const int LinkStatus = 0x8B82;
        public const int TriangleStrip = 5;
        public const int Texture0 = 0x84C0;
        public const int Renderer = 0x1F01;
        public const int Extensions = 0x1F03;
        public const int ColorBufferBit = 0x4000;
        public const int ScissorTest = 0x0C11;

        [DllImport(Lib)] public static extern IntPtr glGetString(int name);
        [DllImport(Lib)] public static extern int glGetError();
        [DllImport(Lib)] public static extern void glGenTextures(int n, uint[] tex);
        [DllImport(Lib)] public static extern void glBindTexture(int target, uint tex);
        [DllImport(Lib)] public static extern void glActiveTexture(int unit);
        [DllImport(Lib)] public static extern void glTexParameteri(int target, int name, int value);
        [DllImport(Lib)] public static extern void glTexImage2D(int target, int level, int internalFormat, int w, int h, int border, int format, int type, IntPtr data);
        [DllImport(Lib)] public static extern void glGenFramebuffers(int n, uint[] fb);
        [DllImport(Lib)] public static extern void glBindFramebuffer(int target, uint fb);
        [DllImport(Lib)] public static extern void glFramebufferTexture2D(int target, int attachment, int texTarget, uint tex, int level);
        [DllImport(Lib)] public static extern int glCheckFramebufferStatus(int target);
        [DllImport(Lib)] public static extern void glViewport(int x, int y, int w, int h);
        [DllImport(Lib)] public static extern void glClearColor(float r, float g, float b, float a);
        [DllImport(Lib)] public static extern void glEnable(int cap);
        [DllImport(Lib)] public static extern void glDisable(int cap);
        [DllImport(Lib)] public static extern void glScissor(int x, int y, int w, int h);
        [DllImport(Lib)] public static extern void glClear(int mask);
        [DllImport(Lib)] public static extern uint glCreateShader(int type);
        [DllImport(Lib)] public static extern void glShaderSource(uint shader, int count, string[] src, IntPtr lengths);
        [DllImport(Lib)] public static extern void glCompileShader(uint shader);
        [DllImport(Lib)] public static extern void glGetShaderiv(uint shader, int name, out int value);
        [DllImport(Lib)] public static extern void glGetShaderInfoLog(uint shader, int size, out int len, StringBuilder log);
        [DllImport(Lib)] public static extern uint glCreateProgram();
        [DllImport(Lib)] public static extern void glAttachShader(uint program, uint shader);
        [DllImport(Lib)] public static extern void glBindAttribLocation(uint program, uint index, string name);
        [DllImport(Lib)] public static extern void glLinkProgram(uint program);
        [DllImport(Lib)] public static extern void glGetProgramiv(uint program, int name, out int value);
        [DllImport(Lib)] public static extern void glUseProgram(uint program);
        [DllImport(Lib)] public static extern int glGetUniformLocation(uint program, string name);
        [DllImport(Lib)] public static extern void glUniform1i(int loc, int value);
        [DllImport(Lib)] public static extern void glEnableVertexAttribArray(uint index);
        [DllImport(Lib)] public static extern void glVertexAttribPointer(uint index, int size, int type, byte normalized, int stride, IntPtr ptr);
        [DllImport(Lib)] public static extern void glDrawArrays(int mode, int first, int count);
        [DllImport(Lib)] public static extern void glFinish();
        [DllImport(Lib)] public static extern void glReadPixels(int x, int y, int w, int h, int format, int type, byte[] data);

        public static string Str(int name)
        {
            IntPtr p = glGetString(name);
            return p == IntPtr.Zero ? "(null)" : Marshal.PtrToStringAnsi(p);
        }
    }

    internal enum Import
    {
        TizenNative,
        DmaBuf,
    }

    internal sealed class GlSink
    {
        private const int W = 320;
        private const int H = 180;

        private struct Job
        {
            public string Tag;
            public int N;
            public IntPtr Player;
            public IntPtr Packet;
            public IntPtr Surface;
            public int RawFd;
            public int RawW, RawH, YOff, UvOff, YPitch, UvPitch, RawColour;
            public Action Release;
            public bool Paint;
            public Action Run;
        }

        private readonly WlWindow window;
        private readonly BlockingCollection<Job> jobs = new BlockingCollection<Job>();
        private readonly ManualResetEventSlim started = new ManualResetEventSlim(false);
        private int pending;
        private IntPtr display;
        private IntPtr surface;
        private Egl.CreateImageKHR createImage;
        private Egl.DestroyImageKHR destroyImage;
        private Egl.ImageTargetTexture2DOES targetTexture;
        private uint externalTex;
        private uint fbo;
        private GCHandle quad;
        private string lastLayoutTag;

        private long imports;
        private long importFailures;
        private long importTicks;
        private long drawTicks;
        private long swapTicks;
        private long readbacks;
        private long withPicture;

        public GlSink(WlWindow window)
        {
            this.window = window;
        }

        public bool Ready { get; private set; }
        public bool HasTizenNative { get; private set; }
        public volatile Import Method;
        public volatile int ColorSpace = Egl.ItuRec709;

        public void Start()
        {
            new Thread(Loop, 16 << 20) { IsBackground = true, Name = "gl" }.Start();
            started.Wait(10000);
        }

        public void Submit(string tag, int n, IntPtr player, IntPtr packet, IntPtr surface)
        {
            Interlocked.Increment(ref pending);
            jobs.Add(new Job { Tag = tag, N = n, Player = player, Packet = packet, Surface = surface, RawFd = -1 });
        }

        private volatile bool painting;

        public void StartPaint()
        {
            painting = true;
            new Thread(() =>
            {
                int n = 0;
                while (painting)
                {
                    if (Volatile.Read(ref pending) < 2)
                    {
                        Interlocked.Increment(ref pending);
                        jobs.Add(new Job { Paint = true, N = n++, RawFd = -1 });
                    }
                    Thread.Sleep(33);
                }
            }) { IsBackground = true, Name = "paint" }.Start();
        }

        public void StopPaint()
        {
            painting = false;
        }

        public void Invoke(Action run)
        {
            Interlocked.Increment(ref pending);
            jobs.Add(new Job { Run = run, RawFd = -1 });
        }

        public void Swap()
        {
            Egl.eglSwapBuffers(display, surface);
        }

        private void PaintOverlay(int n)
        {
            if (window == null) return;
            Gles.glBindFramebuffer(Gles.Framebuffer, 0);
            Gles.glViewport(0, 0, window.Width, window.Height);
            Gles.glClearColor(0, 0, 0, 0);
            Gles.glClear(Gles.ColorBufferBit);
            Gles.glEnable(Gles.ScissorTest);
            int barW = window.Width / 3;
            int x = (n * 12) % (window.Width + barW) - barW;
            Gles.glScissor(Math.Max(0, x), window.Height / 10, Math.Max(1, Math.Min(barW, window.Width - Math.Max(0, x))), window.Height / 12);
            Gles.glClearColor(0.05f, 0.05f, 0.05f, 0.6f);
            Gles.glClear(Gles.ColorBufferBit);
            Gles.glScissor(window.Width / 20, window.Height * 17 / 20, window.Width / 8, window.Height / 20);
            Gles.glClearColor(0.95f, 0.3f, 0.2f, 1f);
            Gles.glClear(Gles.ColorBufferBit);
            Gles.glDisable(Gles.ScissorTest);
            Egl.eglSwapBuffers(display, surface);
        }

        public void SubmitRaw(string tag, int n, int fd, int w, int h, int yOff, int uvOff, int yPitch, int uvPitch, int colour, Action release)
        {
            Interlocked.Increment(ref pending);
            jobs.Add(new Job { Tag = tag, N = n, RawFd = fd, RawW = w, RawH = h, YOff = yOff, UvOff = uvOff, YPitch = yPitch, UvPitch = uvPitch, RawColour = colour, Release = release });
        }

        public string Drain(string tag, int timeoutMs)
        {
            var sw = Stopwatch.StartNew();
            while (Volatile.Read(ref pending) > 0 && sw.ElapsedMilliseconds < timeoutMs) Thread.Sleep(5);
            double ms = Stopwatch.Frequency / 1000.0;
            long n = Interlocked.Exchange(ref imports, 0);
            long failed = Interlocked.Exchange(ref importFailures, 0);
            long it = Interlocked.Exchange(ref importTicks, 0);
            long dt = Interlocked.Exchange(ref drawTicks, 0);
            long st = Interlocked.Exchange(ref swapTicks, 0);
            long rb = Interlocked.Exchange(ref readbacks, 0);
            long lit = Interlocked.Exchange(ref withPicture, 0);
            string summary = "imported=" + n + " failed=" + failed
                + (n > 0 ? " import=" + (it / ms / n).ToString("0.00") + "ms draw=" + (dt / ms / n).ToString("0.00") + "ms swap=" + (st / ms / n).ToString("0.00") + "ms" : "")
                + " readbacks=" + rb + " with-picture=" + lit;
            Log.Line(tag + " GL RESULT " + summary + " pending=" + Volatile.Read(ref pending));
            return summary;
        }

        private void Loop()
        {
            try
            {
                Ready = Init();
            }
            catch (Exception e)
            {
                Log.Line("gl init exception " + e.GetType().Name + ": " + e.Message);
            }
            started.Set();
            if (!Ready) return;
            foreach (Job job in jobs.GetConsumingEnumerable())
            {
                try
                {
                    if (job.Run != null)
                    {
                        job.Run();
                        continue;
                    }
                    if (job.Paint)
                    {
                        PaintOverlay(job.N);
                        continue;
                    }
                    Process(job);
                }
                catch (Exception e)
                {
                    Log.Line(job.Tag + " gl #" + job.N + " exception " + e.GetType().Name + ": " + e.Message);
                }
                finally
                {
                    if (job.Paint || job.Run != null)
                    {
                    }
                    else if (job.Release != null)
                    {
                        job.Release();
                    }
                    else
                    {
                        int r = Es.esplusplayer_decoded_buffer_destroy(job.Player, job.Packet);
                        if (r != 0) Log.Line(job.Tag + " gl #" + job.N + " buffer_destroy -> " + r);
                    }
                    Interlocked.Decrement(ref pending);
                }
            }
        }

        private bool Init()
        {
            display = Egl.eglGetDisplay(window != null ? window.WlDisplay : IntPtr.Zero);
            Log.Line("egl display 0x" + display.ToString("x") + " from " + (window != null ? "wl_display" : "default") + " err=0x" + Egl.eglGetError().ToString("x"));
            if (display == IntPtr.Zero) return false;
            if (Egl.eglInitialize(display, out int major, out int minor) == 0)
            {
                Log.Line("eglInitialize failed err=0x" + Egl.eglGetError().ToString("x"));
                return false;
            }
            string eglExt = Egl.Str(display, Egl.Extensions);
            HasTizenNative = eglExt.Contains("EGL_TIZEN_image_native_surface");
            Log.Line("egl " + major + "." + minor + " vendor=" + Egl.Str(display, Egl.Vendor) + " version=" + Egl.Str(display, Egl.Version));
            Log.Line("egl tizen native surface ext=" + HasTizenNative + " dma_buf_import=" + eglExt.Contains("EGL_EXT_image_dma_buf_import") + " all=" + eglExt);
            Egl.eglBindAPI(Egl.OpenGlEsApi);
            var configs = new IntPtr[1];
            int surfaceBit = window != null ? Egl.WindowBit : Egl.PbufferBit;
            int[] cfgAttribs = { Egl.SurfaceType, surfaceBit, Egl.RenderableType, Egl.Es2Bit, Egl.Red, 8, Egl.Green, 8, Egl.Blue, 8, Egl.Alpha, 8, Egl.None };
            if (Egl.eglChooseConfig(display, cfgAttribs, configs, 1, out int num) == 0 || num == 0)
            {
                Log.Line("eglChooseConfig failed num=" + num + " err=0x" + Egl.eglGetError().ToString("x"));
                return false;
            }
            surface = window != null
                ? Egl.eglCreateWindowSurface(display, configs[0], window.EglWindow, null)
                : Egl.eglCreatePbufferSurface(display, configs[0], new[] { Egl.Width, 16, Egl.Height, 16, Egl.None });
            IntPtr ctx = Egl.eglCreateContext(display, configs[0], IntPtr.Zero, new[] { Egl.ContextClientVersion, 2, Egl.None });
            if (surface == IntPtr.Zero || ctx == IntPtr.Zero || Egl.eglMakeCurrent(display, surface, surface, ctx) == 0)
            {
                Log.Line("egl context failed surface=0x" + surface.ToString("x") + " ctx=0x" + ctx.ToString("x") + " err=0x" + Egl.eglGetError().ToString("x"));
                return false;
            }
            string glExt = Gles.Str(Gles.Extensions);
            Log.Line("gl renderer=" + Gles.Str(Gles.Renderer) + " egl_image_external=" + glExt.Contains("GL_OES_EGL_image_external") + " surface=" + (window != null ? "window " + window.Width + "x" + window.Height : "pbuffer"));

            IntPtr ci = Egl.eglGetProcAddress("eglCreateImageKHR");
            IntPtr di = Egl.eglGetProcAddress("eglDestroyImageKHR");
            IntPtr tt = Egl.eglGetProcAddress("glEGLImageTargetTexture2DOES");
            if (ci == IntPtr.Zero || di == IntPtr.Zero || tt == IntPtr.Zero)
            {
                Log.Line("missing procs createImage=0x" + ci.ToString("x") + " destroyImage=0x" + di.ToString("x") + " targetTexture=0x" + tt.ToString("x"));
                return false;
            }
            createImage = Marshal.GetDelegateForFunctionPointer<Egl.CreateImageKHR>(ci);
            destroyImage = Marshal.GetDelegateForFunctionPointer<Egl.DestroyImageKHR>(di);
            targetTexture = Marshal.GetDelegateForFunctionPointer<Egl.ImageTargetTexture2DOES>(tt);

            var ids = new uint[1];
            Gles.glGenTextures(1, ids);
            uint target = ids[0];
            Gles.glBindTexture(Gles.Texture2D, target);
            Gles.glTexImage2D(Gles.Texture2D, 0, Gles.Rgba, W, H, 0, Gles.Rgba, Gles.UnsignedByte, IntPtr.Zero);
            Gles.glGenFramebuffers(1, ids);
            fbo = ids[0];
            Gles.glBindFramebuffer(Gles.Framebuffer, fbo);
            Gles.glFramebufferTexture2D(Gles.Framebuffer, Gles.ColorAttachment0, Gles.Texture2D, target, 0);
            int fbStatus = Gles.glCheckFramebufferStatus(Gles.Framebuffer);
            if (fbStatus != Gles.FramebufferComplete)
            {
                Log.Line("fbo incomplete 0x" + fbStatus.ToString("x"));
                return false;
            }

            Gles.glGenTextures(1, ids);
            externalTex = ids[0];
            Gles.glActiveTexture(Gles.Texture0);
            Gles.glBindTexture(Gles.TextureExternalOes, externalTex);
            Gles.glTexParameteri(Gles.TextureExternalOes, Gles.MinFilter, Gles.Linear);
            Gles.glTexParameteri(Gles.TextureExternalOes, Gles.MagFilter, Gles.Linear);
            Gles.glTexParameteri(Gles.TextureExternalOes, Gles.WrapS, Gles.ClampToEdge);
            Gles.glTexParameteri(Gles.TextureExternalOes, Gles.WrapT, Gles.ClampToEdge);

            uint vs = Compile(Gles.VertexShader, "attribute vec2 p;\nvarying vec2 uv;\nvoid main() { uv = vec2(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5); gl_Position = vec4(p, 0.0, 1.0); }\n");
            uint fs = Compile(Gles.FragmentShader, "#extension GL_OES_EGL_image_external : require\nprecision mediump float;\nuniform samplerExternalOES t;\nvarying vec2 uv;\nvoid main() { gl_FragColor = texture2D(t, uv); }\n");
            if (vs == 0 || fs == 0) return false;
            uint program = Gles.glCreateProgram();
            Gles.glAttachShader(program, vs);
            Gles.glAttachShader(program, fs);
            Gles.glBindAttribLocation(program, 0, "p");
            Gles.glLinkProgram(program);
            Gles.glGetProgramiv(program, Gles.LinkStatus, out int linked);
            if (linked == 0)
            {
                Log.Line("program link failed");
                return false;
            }
            Gles.glUseProgram(program);
            Gles.glUniform1i(Gles.glGetUniformLocation(program, "t"), 0);
            quad = GCHandle.Alloc(new float[] { -1, -1, 1, -1, -1, 1, 1, 1 }, GCHandleType.Pinned);
            Gles.glEnableVertexAttribArray(0);
            Gles.glVertexAttribPointer(0, 2, Gles.Float, 0, 0, quad.AddrOfPinnedObject());
            if (window != null)
            {
                Gles.glBindFramebuffer(Gles.Framebuffer, 0);
                Gles.glViewport(0, 0, window.Width, window.Height);
                Gles.glClearColor(0.1f, 0.1f, 0.3f, 1);
                Gles.glClear(Gles.ColorBufferBit);
                Log.Line("first swap -> " + Egl.eglSwapBuffers(display, surface) + " err=0x" + Egl.eglGetError().ToString("x"));
            }
            Log.Line("gl ready, gl error 0x" + Gles.glGetError().ToString("x"));
            return true;
        }

        private static uint Compile(int type, string src)
        {
            uint s = Gles.glCreateShader(type);
            Gles.glShaderSource(s, 1, new[] { src }, IntPtr.Zero);
            Gles.glCompileShader(s);
            Gles.glGetShaderiv(s, Gles.CompileStatus, out int ok);
            if (ok != 0) return s;
            var log = new StringBuilder(1024);
            Gles.glGetShaderInfoLog(s, log.Capacity, out _, log);
            Log.Line("shader compile failed: " + log);
            return 0;
        }

        private void Process(Job job)
        {
            long t0 = Stopwatch.GetTimestamp();
            IntPtr image = job.RawFd >= 0
                ? ImportRaw(job)
                : Method == Import.TizenNative
                ? createImage(display, IntPtr.Zero, Egl.NativeSurfaceTizen, job.Surface, new[] { Egl.ImagePreserved, 1, Egl.None })
                : ImportDmaBuf(job);
            if (image == IntPtr.Zero)
            {
                long failed = Interlocked.Increment(ref importFailures);
                if (failed <= 3) Log.Line(job.Tag + " gl #" + job.N + " eglCreateImageKHR(" + (job.RawFd >= 0 ? "raw" : Method.ToString()) + ") failed err=0x" + Egl.eglGetError().ToString("x"));
                return;
            }
            Gles.glBindTexture(Gles.TextureExternalOes, externalTex);
            targetTexture(Gles.TextureExternalOes, image);
            long t1 = Stopwatch.GetTimestamp();

            if (job.N <= 3 || job.N % 30 == 0) Readback(job, (t1 - t0) * 1000.0 / Stopwatch.Frequency);

            long t2 = Stopwatch.GetTimestamp();
            if (window != null)
            {
                Gles.glBindFramebuffer(Gles.Framebuffer, 0);
                Gles.glViewport(0, 0, window.Width, window.Height);
                Gles.glDrawArrays(Gles.TriangleStrip, 0, 4);
            }
            else
            {
                Gles.glBindFramebuffer(Gles.Framebuffer, fbo);
                Gles.glViewport(0, 0, W, H);
                Gles.glDrawArrays(Gles.TriangleStrip, 0, 4);
                Gles.glFinish();
            }
            long t3 = Stopwatch.GetTimestamp();
            if (window != null && Egl.eglSwapBuffers(display, surface) == 0 && job.N <= 3)
            {
                Log.Line(job.Tag + " gl #" + job.N + " swap failed err=0x" + Egl.eglGetError().ToString("x"));
            }
            long t4 = Stopwatch.GetTimestamp();
            destroyImage(display, image);
            Interlocked.Increment(ref imports);
            Interlocked.Add(ref importTicks, t1 - t0);
            Interlocked.Add(ref drawTicks, t3 - t2);
            Interlocked.Add(ref swapTicks, t4 - t3);
        }

        private void Readback(Job job, double importMs)
        {
            Gles.glBindFramebuffer(Gles.Framebuffer, fbo);
            Gles.glViewport(0, 0, W, H);
            Gles.glDrawArrays(Gles.TriangleStrip, 0, 4);
            var px = new byte[W * H * 4];
            Gles.glReadPixels(0, 0, W, H, Gles.Rgba, Gles.UnsignedByte, px);
            int err = Gles.glGetError();
            long sum = 0;
            var seen = new bool[256];
            int distinct = 0;
            for (int i = 0; i < px.Length; i += 4)
            {
                int lum = (px[i] * 2 + px[i + 1] * 5 + px[i + 2]) >> 3;
                sum += px[i] + px[i + 1] + px[i + 2];
                if (!seen[lum]) { seen[lum] = true; distinct++; }
            }
            Interlocked.Increment(ref readbacks);
            if (sum > 0 && distinct > 8) Interlocked.Increment(ref withPicture);
            Log.Line(job.Tag + " gl #" + job.N + " " + Method + " import " + importMs.ToString("0.00") + "ms readback rgb-sum=" + sum + " luma-distinct=" + distinct
                + " samples " + Pixel(px, W / 2, H / 2) + " " + Pixel(px, W / 8, H / 8) + " " + Pixel(px, W * 7 / 8, H * 7 / 8) + " glerr=0x" + err.ToString("x"));
        }

        public static string RawPath = "dmabuf";
        private IntPtr bufmgr;
        private readonly System.Collections.Generic.Dictionary<int, IntPtr> importedBos = new System.Collections.Generic.Dictionary<int, IntPtr>();
        private int rawLogs;

        private IntPtr ImportRaw(Job job)
        {
            if (RawPath == "dmabuf") return ImportRawDmaBuf(job);
            if (bufmgr == IntPtr.Zero) bufmgr = Tbm.tbm_bufmgr_init(-1);
            if (!importedBos.TryGetValue(job.RawFd, out IntPtr bo))
            {
                bo = Tbm.tbm_bo_import_fd(bufmgr, job.RawFd);
                importedBos[job.RawFd] = bo;
                Log.Line(job.Tag + " tbm bufmgr=0x" + bufmgr.ToString("x") + " bo_import_fd(" + job.RawFd + ") -> 0x" + bo.ToString("x") + (bo != IntPtr.Zero ? " size=" + Tbm.tbm_bo_size(bo) : ""));
            }
            if (bo == IntPtr.Zero) return IntPtr.Zero;
            var info = new TbmInfo
            {
                Width = (uint)job.RawW,
                Height = (uint)job.RawH,
                Format = 0x3231564E,
                Bpp = 12,
                NumPlanes = 2,
                P0 = new TbmPlane { Offset = (uint)job.YOff, Stride = (uint)job.YPitch, Size = (uint)(job.YPitch * job.RawH) },
                P1 = new TbmPlane { Offset = (uint)job.UvOff, Stride = (uint)job.UvPitch, Size = (uint)(job.UvPitch * job.RawH / 2) },
            };
            info.Size = info.P0.Size + info.P1.Size;
            IntPtr mem = Marshal.AllocHGlobal(1024);
            IntPtr surf;
            try
            {
                Marshal.StructureToPtr(info, mem, false);
                surf = Tbm.tbm_surface_internal_create_with_bos(mem, new[] { bo }, 1);
            }
            finally
            {
                Marshal.FreeHGlobal(mem);
            }
            if (surf == IntPtr.Zero)
            {
                if (rawLogs++ < 3) Log.Line(job.Tag + " tbm create_with_bos failed");
                return IntPtr.Zero;
            }
            IntPtr image;
            if (RawPath == "tbm-native")
            {
                image = createImage(display, IntPtr.Zero, Egl.NativeSurfaceTizen, surf, new[] { Egl.ImagePreserved, 1, Egl.None });
            }
            else
            {
                int fd = Tbm.tbm_bo_export_fd(bo);
                if (rawLogs++ < 3) Log.Line(job.Tag + " tbm export fd -> " + fd);
                var j = job;
                j.RawFd = fd;
                image = fd < 0 ? IntPtr.Zero : ImportRawDmaBuf(j);
                if (fd >= 0) Tbm.close(fd);
            }
            if (image == IntPtr.Zero && rawLogs++ < 6) Log.Line(job.Tag + " " + RawPath + " import failed err=0x" + Egl.eglGetError().ToString("x"));
            Tbm.tbm_surface_destroy(surf);
            return image;
        }

        private IntPtr ImportRawDmaBuf(Job job)
        {
            return createImage(display, IntPtr.Zero, Egl.LinuxDmaBuf, IntPtr.Zero, new[]
            {
                Egl.Width, job.RawW,
                Egl.Height, job.RawH,
                Egl.DrmFourcc, 0x3231564E,
                Egl.PlaneFd[0], job.RawFd, Egl.PlaneOffset[0], job.YOff, Egl.PlanePitch[0], job.YPitch,
                Egl.PlaneFd[1], job.RawFd, Egl.PlaneOffset[1], job.UvOff, Egl.PlanePitch[1], job.UvPitch,
                Egl.YuvColorSpaceHint, job.RawColour,
                Egl.SampleRangeHint, Egl.YuvNarrowRange,
                Egl.None,
            });
        }

        private IntPtr ImportDmaBuf(Job job)
        {
            Tbm.GetInfo(job.Surface, out TbmInfo info);
            int planes = (int)Math.Min(Math.Max(info.NumPlanes, 1u), 3u);
            var fds = new int[] { -1, -1, -1 };
            var attribs = new System.Collections.Generic.List<int>
            {
                Egl.Width, (int)info.Width,
                Egl.Height, (int)info.Height,
                Egl.DrmFourcc, (int)info.Format,
            };
            string layout = "";
            try
            {
                for (int plane = 0; plane < planes; plane++)
                {
                    Tbm.tbm_surface_internal_get_plane_data(job.Surface, plane, out uint size, out uint offset, out uint pitch);
                    int boIdx = Tbm.tbm_surface_internal_get_plane_bo_idx(job.Surface, plane);
                    IntPtr bo = Tbm.tbm_surface_internal_get_bo(job.Surface, boIdx);
                    fds[plane] = bo == IntPtr.Zero ? -1 : Tbm.tbm_bo_export_fd(bo);
                    layout += " plane" + plane + "[bo=" + boIdx + " bo_size=" + (bo == IntPtr.Zero ? -1 : Tbm.tbm_bo_size(bo)) + " fd=" + fds[plane] + " size=" + size + " off=" + offset + " pitch=" + pitch + "]";
                    if (fds[plane] < 0) return IntPtr.Zero;
                    attribs.Add(Egl.PlaneFd[plane]); attribs.Add(fds[plane]);
                    attribs.Add(Egl.PlaneOffset[plane]); attribs.Add((int)offset);
                    attribs.Add(Egl.PlanePitch[plane]); attribs.Add((int)pitch);
                }
                if (lastLayoutTag != job.Tag)
                {
                    lastLayoutTag = job.Tag;
                    Log.Line(job.Tag + " gl dma-buf layout " + info.Width + "x" + info.Height + " fmt=" + FourCC(info.Format) + " bpp=" + info.Bpp + " bos=" + Tbm.tbm_surface_internal_get_num_bos(job.Surface) + layout);
                }
                attribs.Add(Egl.YuvColorSpaceHint); attribs.Add(ColorSpace);
                attribs.Add(Egl.SampleRangeHint); attribs.Add(Egl.YuvNarrowRange);
                attribs.Add(Egl.None);
                return createImage(display, IntPtr.Zero, Egl.LinuxDmaBuf, IntPtr.Zero, attribs.ToArray());
            }
            finally
            {
                foreach (int fd in fds) if (fd >= 0) Tbm.close(fd);
            }
        }

        public static string FourCC(uint f)
        {
            var c = new char[4];
            for (int i = 0; i < 4; i++)
            {
                byte b = (byte)(f >> (8 * i));
                c[i] = b >= 32 && b < 127 ? (char)b : '?';
            }
            return new string(c) + "(0x" + f.ToString("x") + ")";
        }

        private static string Pixel(byte[] px, int x, int y)
        {
            int i = (y * W + x) * 4;
            return "(" + x + "," + y + ")=#" + px[i].ToString("x2") + px[i + 1].ToString("x2") + px[i + 2].ToString("x2");
        }
    }
}
