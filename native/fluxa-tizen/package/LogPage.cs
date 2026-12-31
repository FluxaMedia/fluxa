using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

/// The app's session log on the local network, to read only: http://TV:8098/ (this run)
/// and /previous (the last one). Links are cut to their host, because stream links can
/// hold an account key.
/// Unless built with FLUXA_TV_TESTS=0 also /storage (what Fluxa keeps on the TV), /threads
/// (where every thread is), /freeze (the same, saved while Fluxa was last frozen; kept
/// after a restart), /top and the commands under /cmd/.
internal static class LogPage
{
    private const int Port = 8098;
    private static readonly Regex Link = new Regex(@"(https?://)(?:[^/\s""'@]*@)?([^/\s""'?]+)[^\s""']*");
    private static string data;

    public static void Start(string directory)
    {
        data = directory;
        new Thread(Serve) { IsBackground = true, Name = "log-page" }.Start();
#if TV_TESTS
        new Thread(WatchForFreeze) { IsBackground = true, Name = "freeze-watch" }.Start();
#endif
    }

#if TV_TESTS
    [DllImport("fluxa")]
    private static extern int fluxa_busy_ms();

    // Saves where every thread is once the main loop has stood still for 5 s,
    // and again after 15 s: a thread in the same place both times is stuck.
    private static void WatchForFreeze()
    {
        try
        {
            var file = Path.Combine(data, "fluxa.freeze.txt");
            var saved = 0;
            while (true)
            {
                Thread.Sleep(1000);
                var busy = fluxa_busy_ms();
                if (busy < 5000)
                {
                    saved = 0;
                    continue;
                }
                if (saved == 2 || (saved == 1 && busy < 15000))
                    continue;
                var text = "== main loop stuck for " + busy + " ms at " + DateTime.Now + "\n" + Threads() + "\n";
                if (saved == 0)
                    File.WriteAllText(file, text);
                else
                    File.AppendAllText(file, text);
                saved++;
                Console.Error.WriteLine("fluxa: frozen for " + busy + " ms, saved where every thread is to /freeze");
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
        }
    }
#endif

    [DllImport("fluxa")]
    private static extern void fluxa_log_show();

    private static void Serve()
    {
        try
        {
            var listener = new TcpListener(IPAddress.Any, Port);
            listener.Server.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true);
            listener.Start();
            while (true)
            {
                var client = listener.AcceptTcpClient();
                ThreadPool.QueueUserWorkItem(_ => Answer(client));
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
        }
    }

    private static void Answer(TcpClient client)
    {
        try
        {
            using (client)
            {
                client.ReceiveTimeout = client.SendTimeout = 10000;
                var stream = client.GetStream();
                var buffer = new byte[4096];
                var read = stream.Read(buffer, 0, buffer.Length);
                var words = Encoding.ASCII.GetString(buffer, 0, read).Split(' ');
                var path = words.Length > 1 ? words[1] : "/";
#if TV_TESTS
                if (path.StartsWith("/cmd/"))
                {
                    Reply(stream, Command(path));
                    return;
                }
#endif
                var name = path.StartsWith("/previous") ? "logs/previous.log" : "logs/session.log";
#if TV_TESTS
                var text = path.StartsWith("/storage") ? Storage()
                    : path.StartsWith("/threads") ? Threads()
                    : path.StartsWith("/top") ? Top()
                    : Read(path.StartsWith("/freeze") ? "fluxa.freeze.txt" : name);
#else
                var text = Read(name);
#endif
                var body = Encoding.UTF8.GetBytes(text);
                var head = Encoding.ASCII.GetBytes(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\n" +
                    "Cache-Control: no-store\r\nConnection: close\r\nContent-Length: " + body.Length + "\r\n\r\n");
                stream.Write(head, 0, head.Length);
                stream.Write(body, 0, body.Length);
            }
        }
        catch (Exception)
        {
            // the reader went away
        }
    }

#if TV_TESTS
    [DllImport("fluxa")]
    private static extern int fluxa_command(string kind, string value);

    private static void Reply(NetworkStream stream, string text)
    {
        var body = Encoding.UTF8.GetBytes(text + "\n");
        var head = Encoding.ASCII.GetBytes(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\n" +
            "Cache-Control: no-store\r\nConnection: close\r\nContent-Length: " + body.Length + "\r\n\r\n");
        stream.Write(head, 0, head.Length);
        stream.Write(body, 0, body.Length);
    }

    private static string Param(string query, string key)
    {
        foreach (var pair in query.Split('&'))
        {
            var at = pair.IndexOf('=');
            var name = at < 0 ? pair : pair.Substring(0, at);
            if (name == key)
                return Uri.UnescapeDataString((at < 0 ? "" : pair.Substring(at + 1)).Replace('+', ' '));
        }
        return "";
    }

    /// Test commands for driving the app from a computer (remote.rs runs them):
    /// /cmd/play?url=, /cmd/key?k=, /cmd/media?name=&value=, /cmd/action?json=, /cmd/exit.
    private static string Command(string target)
    {
        var at = target.IndexOf('?');
        var path = at < 0 ? target : target.Substring(0, at);
        var query = at < 0 ? "" : target.Substring(at + 1);
        string kind, value;
        switch (path)
        {
            case "/cmd/play": kind = "play"; value = Param(query, "url"); break;
            case "/cmd/key": kind = "key"; value = Param(query, "k").ToLowerInvariant(); break;
            case "/cmd/media":
                kind = "media";
                var number = Param(query, "value");
                value = Param(query, "name") + " " + (number.Length > 0 ? number : "0");
                break;
            case "/cmd/action": kind = "action"; value = Param(query, "json"); break;
            case "/cmd/profile": kind = "profile"; value = ""; break;
            case "/cmd/mpv": kind = "mpv"; value = Param(query, "name") + " " + Param(query, "value"); break;
            case "/cmd/surface": kind = "surface"; value = Param(query, "op"); break;
            case "/cmd/handover": kind = "handover"; value = Param(query, "ms"); break;
            case "/cmd/memory": kind = "memory"; value = Param(query, "value"); break;
            case "/cmd/gpumeter": kind = "gpumeter"; value = Param(query, "ms"); break;
            case "/cmd/details": kind = "details"; value = Param(query, "on"); break;
            case "/cmd/gpukick": kind = "gpukick"; value = Param(query, "on"); break;
            case "/cmd/planes": kind = "planes"; value = ""; break;
            case "/cmd/rate": kind = "rate"; value = Param(query, "fps"); break;
            case "/cmd/screensaver": kind = "screensaver"; value = ""; break;
            case "/cmd/partial": kind = "partial"; value = Param(query, "value"); break;
            case "/cmd/exit": kind = "exit"; value = ""; break;
            default: return "commands: /cmd/play /cmd/profile /cmd/mpv /cmd/surface /cmd/key /cmd/media /cmd/action /cmd/exit";
        }
        try
        {
            return fluxa_command(kind, value) == 0 ? kind + " queued" : kind + " refused";
        }
        catch (Exception error)
        {
            return "not ready: " + error.Message;
        }
    }

    private static string Storage()
    {
        var text = new StringBuilder();
        var app = Path.GetDirectoryName(Path.GetFullPath(data).TrimEnd('/'));
        try
        {
            var disk = new DriveInfo(data);
            text.Append("free " + Size(disk.AvailableFreeSpace) + " of " + Size(disk.TotalSize) + "\n");
        }
        catch (Exception error)
        {
            text.Append("free space unknown: " + error.Message + "\n");
        }
        foreach (var folder in new[] { app, data })
        {
            text.Append("\n" + folder + "\n");
            try
            {
                foreach (var entry in new DirectoryInfo(folder).GetFileSystemInfos())
                {
                    long files = 0;
                    var bytes = Measure(entry, true, ref files);
                    text.Append(Size(bytes).PadLeft(12) + "  " + files.ToString().PadLeft(6) + " files  " + entry.Name + "\n");
                }
            }
            catch (Exception error)
            {
                text.Append(error.Message + "\n");
            }
        }
        return text.ToString();
    }

    private static long Measure(FileSystemInfo entry, bool top, ref long files)
    {
        try
        {
            if (entry is FileInfo file)
            {
                files++;
                return file.Length;
            }
            if (!top && (entry.Attributes & FileAttributes.ReparsePoint) != 0)
                return 0;
            long bytes = 0;
            foreach (var child in ((DirectoryInfo)entry).GetFileSystemInfos())
                bytes += Measure(child, false, ref files);
            return bytes;
        }
        catch (Exception)
        {
            return 0;
        }
    }

    private static string Size(long bytes)
    {
        return (bytes / 1048576.0).ToString("0.0", System.Globalization.CultureInfo.InvariantCulture) + " MB";
    }

    // Every process the app can see, by CPU over one second (100% is one
    // core), for "what else is busy on the TV".
    private static string Top()
    {
        System.Collections.Generic.Dictionary<string, (long Ticks, string Name)> Sample()
        {
            var seen = new System.Collections.Generic.Dictionary<string, (long, string)>();
            foreach (var directory in Directory.GetDirectories("/proc"))
            {
                var pid = Path.GetFileName(directory);
                if (pid.Length == 0 || !char.IsDigit(pid[0]))
                    continue;
                try
                {
                    var stat = File.ReadAllText(Path.Combine(directory, "stat"));
                    var open = stat.IndexOf('(');
                    var close = stat.LastIndexOf(')');
                    var fields = stat.Substring(close + 2).Split(' ');
                    seen[pid] = (long.Parse(fields[11]) + long.Parse(fields[12]),
                        stat.Substring(open + 1, close - open - 1));
                }
                catch (Exception)
                {
                    // gone, or not ours to read
                }
            }
            return seen;
        }
        var before = Sample();
        Thread.Sleep(1000);
        var after = Sample();
        var rows = new System.Collections.Generic.List<(long Ticks, string Line)>();
        foreach (var entry in after)
        {
            before.TryGetValue(entry.Key, out var old);
            var ticks = entry.Value.Ticks - (old.Name == null ? entry.Value.Ticks : old.Ticks);
            rows.Add((ticks, entry.Key + " " + entry.Value.Name));
        }
        rows.Sort((a, b) => b.Ticks.CompareTo(a.Ticks));
        var text = new StringBuilder("CPU over 1 s, 100% = one core; " + after.Count + " processes readable\n");
        for (var n = 0; n < rows.Count && n < 25; n++)
            text.Append(rows[n].Ticks + "%\t" + rows[n].Line + "\n");
        return text.ToString();
    }

    // Code addresses found on each thread's stack, as library+offset, newest
    // call first. Some are leftovers of finished calls.
    private static string Threads()
    {
        var text = new StringBuilder();
        var code = new System.Collections.Generic.List<(long Start, long End, long Offset, string Name)>();
        foreach (var line in File.ReadAllLines("/proc/self/maps"))
        {
            var parts = line.Split(new[] { ' ' }, 6, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length < 6 || parts[1].IndexOf('x') < 0)
                continue;
            var range = parts[0].Split('-');
            code.Add((Convert.ToInt64(range[0], 16), Convert.ToInt64(range[1], 16),
                Convert.ToInt64(parts[2], 16), Path.GetFileName(parts[5].Trim())));
        }
        string Place(long address)
        {
            foreach (var map in code)
                if (address >= map.Start && address < map.End)
                    return map.Name + "+0x" + (address - map.Start + map.Offset).ToString("x");
            return null;
        }
        string Part(string directory, string name)
        {
            try { return File.ReadAllText(Path.Combine(directory, name)).Trim(); }
            catch (Exception error) { return "(" + error.GetType().Name + ")"; }
        }
        foreach (var directory in Directory.GetDirectories("/proc/self/task"))
        {
            var call = Part(directory, "syscall");
            text.Append("\n" + Path.GetFileName(directory) + " " + Part(directory, "comm") + " | " +
                Part(directory, "wchan") + " | " + call + "\n");
            var words = call.Split(' ');
            if (words.Length < 3)
                continue;
            try
            {
                var stack = Convert.ToInt64(words[words.Length - 2], 16);
                text.Append("  at " + Place(Convert.ToInt64(words[words.Length - 1], 16)) + "\n");
                using (var memory = new FileStream("/proc/self/mem", FileMode.Open, FileAccess.Read, FileShare.ReadWrite, 1))
                {
                    var block = new byte[1024];
                    var found = 0;
                    for (var page = 0; page < 16 && found < 60; page++)
                    {
                        memory.Seek(stack + page * block.Length, SeekOrigin.Begin);
                        var read = memory.Read(block, 0, block.Length);
                        for (var at = 0; at + 4 <= read && found < 60; at += 4)
                        {
                            var place = Place(BitConverter.ToUInt32(block, at));
                            if (place == null)
                                continue;
                            text.Append("  " + place + "\n");
                            found++;
                        }
                        if (read < block.Length)
                            break;
                    }
                }
            }
            catch (Exception error)
            {
                text.Append("  " + error.Message + "\n");
            }
        }
        return text.ToString();
    }
#endif

    private static string Read(string name)
    {
        // Routine lines wait in memory (log.rs).
        try { fluxa_log_show(); }
        catch (Exception) { /* libfluxa is not loaded yet */ }
        var file = Path.Combine(data, name);
        if (!File.Exists(file))
            return "no " + name + " yet\n";
        var text = name == "logs/session.log" ? Whole(Path.Combine(data, "logs/session.1.log")) + Whole(file) : Whole(file);
        return name + ", now " + DateTime.UtcNow.ToString("HH:mm:ss") + " UTC\n\n" + Link.Replace(ByTime(text), "$1$2/...");
    }

    private static string Whole(string file)
    {
        if (!File.Exists(file))
            return "";
        using (var log = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        using (var reader = new StreamReader(log, Encoding.UTF8))
            return reader.ReadToEnd();
    }

    /// Lines that waited are written later than they were said: "12:34:56.789 INFO ...".
    private static string ByTime(string text)
    {
        var lines = text.Split('\n');
        var times = new double[lines.Length];
        double last = 0, day = 0;
        for (var at = 0; at < lines.Length; at++)
        {
            if (lines[at].Length > 12 && TimeSpan.TryParse(lines[at].Substring(0, 12),
                System.Globalization.CultureInfo.InvariantCulture, out var time))
            {
                var now = time.TotalSeconds + day;
                if (now < last - 43200)
                {
                    day += 86400;
                    now += 86400;
                }
                last = now;
            }
            times[at] = last;
        }
        // A stable sort, unlike Array.Sort.
        var order = System.Linq.Enumerable.OrderBy(System.Linq.Enumerable.Range(0, lines.Length), at => times[at]);
        return string.Join("\n", System.Linq.Enumerable.Select(order, at => lines[at]));
    }
}
