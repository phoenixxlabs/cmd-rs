// Offline release server stand-in. The test sets ProgramFiles for its own child only.
using System;
using System.IO;

class ReleaseFixture {
    static int Main(string[] args) {
        string dir = Environment.GetEnvironmentVariable("RELEASE_FIXTURE");
        if (String.IsNullOrEmpty(dir)) return 2;
        if (args.Length == 4 && args[0] == "api" && args[1] == "--hostname"
            && args[2] == "github.com" && args[3] == "repos/phoenixxlabs/cmd-rs/releases/latest") {
            Console.WriteLine(File.ReadAllText(Path.Combine(dir, "release.json")));
            return 0;
        }
        if (args.Length != 9 || args[0] != "release" || args[1] != "download" ||
            args[2] != "v99.0.0" || args[3] != "--repo" || args[4] != "github.com/phoenixxlabs/cmd-rs" ||
            args[5] != "--pattern" || args[7] != "--dir") return 3;
        File.WriteAllText(Path.Combine(dir, "requested"), args[6]);
        if (!File.Exists(Path.Combine(dir, "asset"))) return 4;
        File.Copy(Path.Combine(dir, "asset"), Path.Combine(args[8], args[6]));
        return 0;
    }
}
