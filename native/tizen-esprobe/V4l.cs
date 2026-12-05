using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace EsProbe
{
    internal static class V4l
    {
        private const uint QueryCap = 0x80685600;
        private const uint EnumFmt = 0xC0405602;
        private const uint EnumFrameSizes = 0xC02C564A;

        [DllImport("libc", SetLastError = true)] private static extern int open(string path, int flags);
        [DllImport("libc", SetLastError = true)] private static extern int ioctl(int fd, uint req, byte[] arg);
        [DllImport("libc")] private static extern int close(int fd);

        public static void Probe()
        {
            try
            {
                Log.Line("v4l proc " + Flat(File.ReadAllText("/proc/self/status"), "Uid|Gid|Groups"));
                Log.Line("v4l attr " + SafeRead("/proc/self/attr/current"));
            }
            catch (Exception e)
            {
                Log.Line("v4l proc read failed: " + e.Message);
            }
            for (int i = 0; i < 16; i++)
            {
                string path = "/dev/video" + i;
                if (!File.Exists(path)) continue;
                int fd = open(path, 2);
                if (fd < 0)
                {
                    Log.Line("v4l " + path + " open errno=" + Marshal.GetLastWin32Error());
                    continue;
                }
                var cap = new byte[104];
                int r = ioctl(fd, QueryCap, cap);
                if (r != 0)
                {
                    Log.Line("v4l " + path + " querycap errno=" + Marshal.GetLastWin32Error());
                    close(fd);
                    continue;
                }
                uint caps = BitConverter.ToUInt32(cap, 84);
                uint dcaps = BitConverter.ToUInt32(cap, 88);
                Log.Line("v4l " + path + " driver=" + Str(cap, 0, 16) + " card=" + Str(cap, 16, 32) + " bus=" + Str(cap, 48, 32) + " caps=0x" + caps.ToString("x") + " device_caps=0x" + dcaps.ToString("x"));
                foreach (int type in new[] { 1, 2, 9, 10 })
                {
                    var sb = new StringBuilder();
                    for (uint idx = 0; idx < 32; idx++)
                    {
                        var fmt = new byte[64];
                        BitConverter.GetBytes(idx).CopyTo(fmt, 0);
                        BitConverter.GetBytes(type).CopyTo(fmt, 4);
                        if (ioctl(fd, EnumFmt, fmt) != 0) break;
                        uint pix = BitConverter.ToUInt32(fmt, 44);
                        sb.Append(' ').Append(FourCc(pix)).Append('(').Append(Str(fmt, 12, 32)).Append(" flags=").Append(BitConverter.ToUInt32(fmt, 8)).Append(')');
                        var fs = new byte[44];
                        BitConverter.GetBytes(0u).CopyTo(fs, 0);
                        BitConverter.GetBytes(pix).CopyTo(fs, 4);
                        if (ioctl(fd, EnumFrameSizes, fs) == 0)
                        {
                            uint kind = BitConverter.ToUInt32(fs, 8);
                            if (kind == 1) sb.Append("[size ").Append(BitConverter.ToUInt32(fs, 12)).Append('x').Append(BitConverter.ToUInt32(fs, 16));
                            else sb.Append("[sizes ").Append(BitConverter.ToUInt32(fs, 12)).Append('x').Append(BitConverter.ToUInt32(fs, 24)).Append('-').Append(BitConverter.ToUInt32(fs, 16)).Append('x').Append(BitConverter.ToUInt32(fs, 28));
                            sb.Append(']');
                        }
                    }
                    if (sb.Length > 0) Log.Line("v4l " + path + " type " + type + ":" + sb);
                }
                close(fd);
            }
            foreach (string d in new[] { "/dev/dri/card0", "/dev/dri/renderD128", "/dev/dri/card1" })
            {
                if (!File.Exists(d)) { Log.Line("v4l " + d + " missing"); continue; }
                int fd = open(d, 2);
                Log.Line("v4l " + d + " open -> " + (fd < 0 ? "errno=" + Marshal.GetLastWin32Error() : "ok"));
                if (fd >= 0) close(fd);
            }
            Log.Line("v4l RESULT done");
        }

        private static string SafeRead(string p)
        {
            try { return File.ReadAllText(p).Trim('\0', '\n'); } catch (Exception e) { return e.Message; }
        }

        private static string Flat(string status, string keys)
        {
            var sb = new StringBuilder();
            foreach (var line in status.Split('\n'))
                if (System.Text.RegularExpressions.Regex.IsMatch(line, "^(" + keys + "):")) sb.Append(line.Replace('\t', ' ')).Append("; ");
            return sb.ToString();
        }

        private static string Str(byte[] b, int off, int len)
        {
            int n = 0;
            while (n < len && b[off + n] != 0) n++;
            return Encoding.ASCII.GetString(b, off, n);
        }

        private static string FourCc(uint v)
        {
            return new string(new[] { (char)(v & 0xff), (char)((v >> 8) & 0xff), (char)((v >> 16) & 0xff), (char)(v >> 24) });
        }
    }
}
