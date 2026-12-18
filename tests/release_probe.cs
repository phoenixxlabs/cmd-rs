// Stands in for a newer build. With FAILS it passes as a staged file, then fails at the final path.
using System;
using System.IO;
using System.Reflection;

class Probe {
#if X64
    const string Cpu = "x86_64";
#else
    const string Cpu = "x86";
#endif
    static int Main(string[] args) {
#if FAILS
        if (Path.GetFileName(Assembly.GetExecutingAssembly().Location) == "cmd-rs.exe") {
            File.WriteAllText(Path.Combine(Environment.GetEnvironmentVariable("RELEASE_FIXTURE"), "attempted"), "yes");
            return 1;
        }
#endif
        Console.WriteLine("cmd-rs 99.0.0 " + Cpu);
        return 0;
    }
}
