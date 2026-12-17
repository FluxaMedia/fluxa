using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

/// Fluxa's log on the local network, read only: http://TV:8098/ (this run),
/// /previous and /older (the two runs before). Links are cut to their host,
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
                var body = Encoding.UTF8.GetBytes(Read(name));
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
