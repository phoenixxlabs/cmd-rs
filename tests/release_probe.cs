// A staged probe succeeds, then deliberately fails at the final path.
using System;
using System.IO;
using System.Reflection;

class Probe {
    static int Main(string[] args) {
        string name = Path.GetFileName(Assembly.GetExecutingAssembly().Location);
        if (name == "cmd-rs.exe") {
            File.WriteAllText(Path.Combine(Environment.GetEnvironmentVariable("RELEASE_FIXTURE"), "attempted"), "yes");
            return 1;
        }
        Console.WriteLine("cmd-rs 0.2.0 " + (name == "cmd-rs-x64.exe" ? "x86_64" : "x86"));
        return 0;
    }
}
