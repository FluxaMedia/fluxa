using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

/// Fluxa's log on the local network, read only: http://TV:8098/ (this run),
/// /previous and /older (the two runs before), /storage (what Fluxa keeps on the TV). Links are cut to their host,
/// because stream links can hold an account key.
internal static class LogPage
{
    private const int Port = 8098;
    private static readonly Regex Link = new Regex(@"(https?://)(?:[^/\s""'@]*@)?([^/\s""'?]+)[^\s""']*");
    private static string data;

    public static void Start(string directory)
    {
        data = directory;
        try
        {
            // libfluxa moves fluxa.log to fluxa.previous.log when it starts.
            var previous = Path.Combine(data, "fluxa.previous.log");
            if (File.Exists(previous))
                File.Copy(previous, Path.Combine(data, "fluxa.older.log"), true);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
        }
        new Thread(Serve) { IsBackground = true, Name = "log-page" }.Start();
    }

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
                var name = path.StartsWith("/previous") ? "fluxa.previous.log"
                    : path.StartsWith("/older") ? "fluxa.older.log" : "fluxa.log";
                var body = Encoding.UTF8.GetBytes(path.StartsWith("/storage") ? Storage() : Read(name));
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

    private static string Read(string name)
    {
        var file = Path.Combine(data, name);
        if (!File.Exists(file))
            return "no " + name + " yet\n";
        using (var log = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        using (var reader = new StreamReader(log, Encoding.UTF8))
        {
            var header = name + ", written " + File.GetLastWriteTime(file) + ", now " + DateTime.Now +
                "\nCA file /etc/ssl/ca-bundle.pem: " + File.Exists("/etc/ssl/ca-bundle.pem") + "\n\n";
            return header + Link.Replace(reader.ReadToEnd(), "$1$2/...");
        }
    }
}
