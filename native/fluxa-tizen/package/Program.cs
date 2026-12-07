using System;
using System.IO;
using System.Runtime.InteropServices;

internal static class Program
{
    [DllImport("fluxa")]
    private static extern int fluxa_run(int count, string[] args);

    private static int Main(string[] args)
    {
        var directory = Path.GetDirectoryName(typeof(Program).Assembly.Location);
        var library = NativeLibrary.Load(Path.Combine(directory, "lib", "libfluxa.so"));
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly, (name, assembly, path) =>
            name == "fluxa" ? library : IntPtr.Zero);

        var argv = new string[args.Length + 2];
        argv[0] = string.Empty;
        args.CopyTo(argv, 1);
        return fluxa_run(args.Length + 1, argv);
    }
}
