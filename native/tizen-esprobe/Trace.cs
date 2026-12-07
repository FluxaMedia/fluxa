using System;
using System.IO;
using System.Runtime.InteropServices;

namespace EsProbe
{
    internal static class Trace
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int InstallFn(string log, string libs);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int InlineFn(string log);

        private const string Libs = "/usr/lib/omx/libOMX.SDP.AVC.Decoder.so,/usr/lib/omx/libOMX.SDP.DVDE.Decoder.so,/lib/libSDP_OMX_Vdec.so.0,/lib/libSDP_OMX_Core.so.0,/lib/libSDP_OMX_OSAL.so.0,/lib/libSDP_OMX_BaseComponent.so.0,/usr/lib/gstreamer-1.0/libgstomx.so,/usr/lib/libtrackrenderer.so";

        public static void Install(string res, string data)
        {
            string lib = Path.Combine(data, "libv4ltrace.so");
            File.Copy(Path.Combine(res, "libv4ltrace.so"), lib, true);
            IntPtr h = NativeLibrary.Load(lib);
            var install = Marshal.GetDelegateForFunctionPointer<InstallFn>(NativeLibrary.GetExport(h, "v4ltrace_install"));
            var inline = Marshal.GetDelegateForFunctionPointer<InlineFn>(NativeLibrary.GetExport(h, "v4ltrace_inline"));
            int n = inline(Path.Combine(data, "v4l.trace"));
            Log.Line("trace inline hook -> " + n);
        }
    }
}
