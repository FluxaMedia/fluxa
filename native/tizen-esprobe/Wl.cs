using System;
using System.Runtime.InteropServices;

namespace EsProbe
{
    internal sealed class WlWindow
    {
        private const string Ecore = "libecore_wl2.so.1";

        [DllImport(Ecore)] private static extern int ecore_wl2_init();
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_display_connect(IntPtr name);
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_display_get(IntPtr display);
        [DllImport(Ecore)] private static extern void ecore_wl2_sync();
        [DllImport(Ecore)] private static extern void ecore_wl2_display_screen_size_get(IntPtr display, out int w, out int h);
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_window_new(IntPtr display, IntPtr parent, int x, int y, int w, int h);
        [DllImport(Ecore)] private static extern void ecore_wl2_window_alpha_set(IntPtr window, byte alpha);
        [DllImport(Ecore)] private static extern void ecore_wl2_window_show(IntPtr window);
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_window_surface_get(IntPtr window);
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_egl_window_create(IntPtr window, int w, int h);
        [DllImport(Ecore)] private static extern IntPtr ecore_wl2_egl_window_native_get(IntPtr eglWindow);
        [DllImport("libwayland-egl.so.1")] private static extern IntPtr wl_egl_window_create(IntPtr surface, int w, int h);

        public IntPtr WlDisplay { get; private set; }
        public IntPtr EglWindow { get; private set; }
        public IntPtr Window { get; private set; }
        public int Width { get; private set; }
        public int Height { get; private set; }

        public static WlWindow Create()
        {
            var w = new WlWindow();
            try
            {
                return w.Open() ? w : null;
            }
            catch (Exception e)
            {
                Log.Line("wl exception " + e.GetType().Name + ": " + e.Message);
                return null;
            }
        }

        private bool Open()
        {
            Log.Line("wl ecore_wl2_init -> " + ecore_wl2_init());
            IntPtr display = ecore_wl2_display_connect(IntPtr.Zero);
            WlDisplay = display == IntPtr.Zero ? IntPtr.Zero : ecore_wl2_display_get(display);
            Log.Line("wl display_connect -> 0x" + display.ToString("x") + " wl_display=0x" + WlDisplay.ToString("x"));
            if (WlDisplay == IntPtr.Zero) return false;
            ecore_wl2_sync();
            ecore_wl2_display_screen_size_get(display, out int sw, out int sh);
            Width = sw;
            Height = sh;
            IntPtr window = ecore_wl2_window_new(display, IntPtr.Zero, 0, 0, sw, sh);
            Log.Line("wl screen " + sw + "x" + sh + " window_new -> 0x" + window.ToString("x"));
            if (window == IntPtr.Zero || sw <= 0 || sh <= 0) return false;
            Window = window;
            ecore_wl2_window_alpha_set(window, 0);
            ecore_wl2_window_show(window);
            IntPtr handle = ecore_wl2_egl_window_create(window, sw, sh);
            EglWindow = handle == IntPtr.Zero ? IntPtr.Zero : ecore_wl2_egl_window_native_get(handle);
            Log.Line("wl ecore egl_window_create -> 0x" + handle.ToString("x") + " native -> 0x" + EglWindow.ToString("x"));
            if (EglWindow == IntPtr.Zero)
            {
                IntPtr surface = ecore_wl2_window_surface_get(window);
                EglWindow = surface == IntPtr.Zero ? IntPtr.Zero : wl_egl_window_create(surface, sw, sh);
                Log.Line("wl fallback surface 0x" + surface.ToString("x") + " wl_egl_window -> 0x" + EglWindow.ToString("x"));
            }
            return EglWindow != IntPtr.Zero;
        }
    }
}
