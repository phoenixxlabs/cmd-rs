// Runs the real Setup code against private folders and a private registry file.
// Only scripts/build-setup.ps1 -Testing compiles this. See installer_private.py.
using System;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32;

static class InstallerTest {
    static readonly string Base = Environment.GetEnvironmentVariable("CMDRS_SETUP_TEST");

    public static string Place(Environment.SpecialFolder folder) {
        return Path.Combine(Base, folder.ToString());
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode)]
    static extern int RegLoadAppKey(string file, out IntPtr key, int access, int options, int reserved);
    [DllImport("advapi32.dll")]
    static extern int RegOverridePredefKey(IntPtr key, IntPtr replacement);

    static void Dump(string path) {
        using (var key = Registry.CurrentUser.OpenSubKey(path)) {
            if (key == null) return;
            foreach (string name in key.GetValueNames()) Console.WriteLine(path + "|" + name + "=" + key.GetValue(name));
        }
    }

    [STAThread]
    static int Main(string[] args) {
        IntPtr hive;
        if (String.IsNullOrEmpty(Base) || !Directory.Exists(Base)) return 90;
        // This process, and nothing else, now sees the file instead of the user's registry.
        if (RegLoadAppKey(Path.Combine(Base, "user.hive"), out hive, 0xF003F, 0, 0) != 0) return 91;
        if (RegOverridePredefKey(new IntPtr(unchecked((int)0x80000001)), hive) != 0) return 92;
        // A real profile always has this key. Never continue with one.
        if (Registry.CurrentUser.OpenSubKey("Control Panel") != null) return 93;
        if (args.Length == 1 && args[0] == "--dump") {
            Dump(@"Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs");
            Dump(@"Software\PhoenixxLabs\cmd-rs");
            Dump("Environment");
            return 0;
        }
        if (args.Length == 2 && args[0] == "--comspec") {
            Registry.SetValue(@"HKEY_CURRENT_USER\Environment", "ComSpec", args[1]);
            return 0;
        }
        return SetupWindow.Main(args);
    }
}
