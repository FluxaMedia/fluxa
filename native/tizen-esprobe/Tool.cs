using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;

namespace EsProbe
{
    internal static class Tool
    {
        [DllImport("libc", SetLastError = true)] private static extern int chmod(string path, uint mode);

        public static void Run(string res, string data, string name, string args)
        {
            string bin = Path.Combine(data, name);
            File.Copy(Path.Combine(res, name), bin, true);
            Log.Line("tool chmod -> " + chmod(bin, 0x1ed) + " errno=" + Marshal.GetLastWin32Error());
            args = args.Replace("@res", res).Replace("@data", data);
            Log.Line("tool run " + name + " " + args);
            var clock = Stopwatch.StartNew();
            var psi = new ProcessStartInfo(bin, args)
            {
                RedirectStandardError = true,
                RedirectStandardOutput = true,
                UseShellExecute = false,
                WorkingDirectory = data,
            };
            try
            {
                using (var p = Process.Start(psi))
                {
                    p.OutputDataReceived += (o, e) => { if (e.Data != null) Log.Line("ff out " + e.Data); };
                    p.ErrorDataReceived += (o, e) => { if (e.Data != null) Log.Line("ff " + e.Data); };
                    p.BeginOutputReadLine();
                    p.BeginErrorReadLine();
                    while (!p.HasExited && clock.ElapsedMilliseconds < 60000) System.Threading.Thread.Sleep(50);
                    if (!p.HasExited) { p.Kill(); Log.Line("tool killed after 60 s"); }
                    System.Threading.Thread.Sleep(300);
                    Log.Line("tool RESULT exit=" + p.ExitCode + " after " + clock.ElapsedMilliseconds + "ms");
                }
            }
            catch (Exception e)
            {
                Log.Line("tool RESULT failed " + e.GetType().Name + ": " + e.Message);
            }
        }
    }
}
