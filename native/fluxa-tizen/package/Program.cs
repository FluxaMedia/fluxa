using System;
using System.IO;
using System.Runtime.InteropServices;

internal static class Program
{
    private const int MaxStarts = 3;

    [DllImport("fluxa")]
    private static extern int fluxa_run(int count, string[] args);

    [DllImport("libcapi-appfw-app-common.so.0")]
    private static extern string app_get_data_path();

    private static int Main(string[] args)
    {
        var data = app_get_data_path();
#if TV_TESTS
        LogPage.Start(data);
#endif
        var library = LoadUpdate(data);
        if (library == IntPtr.Zero)
        {
            var directory = Path.GetDirectoryName(typeof(Program).Assembly.Location);
            library = NativeLibrary.Load(Path.Combine(directory, "lib", "libfluxa.so"));
        }
        NativeLibrary.SetDllImportResolver(typeof(Program).Assembly, (name, assembly, path) =>
            name == "fluxa" ? library : IntPtr.Zero);

        var argv = new string[args.Length + 2];
        argv[0] = string.Empty;
        args.CopyTo(argv, 1);
        return fluxa_run(args.Length + 1, argv);
    }

    private static IntPtr LoadUpdate(string data)
    {
        var update = Path.Combine(data, "lib-update");
        if (!Directory.Exists(update))
            return IntPtr.Zero;
        try
        {
            var version = new Version(File.ReadAllText(Path.Combine(update, "version")));
            var installed = typeof(Program).Assembly.GetName().Version;
            if (version <= new Version(installed.Major, installed.Minor, installed.Build))
            {
                Directory.Delete(update, true);
                return IntPtr.Zero;
            }
            var marker = Path.Combine(update, "starts");
            var starts = File.Exists(marker) ? int.Parse(File.ReadAllText(marker)) : 0;
            if (starts < MaxStarts)
            {
                File.WriteAllText(marker, (starts + 1).ToString());
                return NativeLibrary.Load(Path.Combine(update, "libfluxa.so"));
            }
            File.WriteAllText(Path.Combine(data, "skipped-update"), version.ToString());
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
        }
        Directory.Delete(update, true);
        return IntPtr.Zero;
    }
}
