using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Management;
using System.Reflection;
using System.Text.RegularExpressions;
using Microsoft.Win32;
using Folder = System.Environment.SpecialFolder;

[assembly: AssemblyTitle("cmd-rs Setup")]
[assembly: AssemblyCompany("PhoenixxLabs")]
[assembly: AssemblyProduct("cmd-rs")]

internal static class Install
{
    public static readonly Assembly App = Assembly.GetExecutingAssembly();
    public static readonly string Version = App.GetName().Version.ToString(3);
#if TESTING
    // tests/installer_test.cs supplies private folders. Never part of a release.
    static string Place(Folder folder) { return InstallerTest.Place(folder); }
#else
    static string Place(Folder folder) { return Environment.GetFolderPath(folder,Environment.SpecialFolderOption.DoNotVerify); }
#endif
    public static readonly string Root = Path.Combine(Place(Folder.LocalApplicationData), @"Programs\cmd-rs");
    public static readonly string Shell = Path.Combine(Root, "cmd-rs.exe");
    public static readonly string Setup = Path.Combine(Root, "cmd-rs-setup.exe");
    public static readonly string Guide = Path.Combine(Root,"Getting_started.txt");
    // Windows Settings starts the installed copy. It can manage everything but its own file.
    public static readonly bool FromInstalled = String.Equals(App.Location,Setup,StringComparison.OrdinalIgnoreCase);
    public static readonly string Fragment = Path.Combine(Place(Folder.LocalApplicationData),
        @"Microsoft\Windows Terminal\Fragments\PhoenixxLabs.cmd-rs\cmd-rs.json");
    static readonly string Menu = Path.Combine(Place(Folder.Programs),"cmd-rs");
    const string Key = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.cmd-rs";
    const string State = @"Software\PhoenixxLabs\cmd-rs";
    static readonly string[] Files = {"cmd-rs.exe","cmd-rs-setup.exe","cmd-rs.ico","LICENSE","COMMERCIAL-LICENSE.md","Getting_started.txt"};
    public static string WtPath { get { return Registry.GetValue(@"HKEY_CURRENT_USER\"+State,"WtPath","") as string ?? ""; } }
    // Windows Terminal also exposes wt.exe. Never resolve the bare name on PATH.
    public static bool IsWtCandidate(string path)
    {
        if(String.IsNullOrWhiteSpace(path) || path.Length<4 || path[1]!=':' || path[2]!='\\' || !File.Exists(path))return false;
        string full=Path.GetFullPath(path);
        if(!String.Equals(Path.GetFileName(full),"wt.exe",StringComparison.OrdinalIgnoreCase))return false;
        if(full.IndexOf(@"\WindowsApps\",StringComparison.OrdinalIgnoreCase)>=0)return false;
        try {
            var info=FileVersionInfo.GetVersionInfo(full);
            return (info.ProductName??"").IndexOf("Windows Terminal",StringComparison.OrdinalIgnoreCase)<0
                && (info.CompanyName??"").IndexOf("Microsoft",StringComparison.OrdinalIgnoreCase)<0;
        } catch(IOException){return false;}
        catch(UnauthorizedAccessException){return false;}
        catch(System.ComponentModel.Win32Exception){return false;}
    }

    public static string FindWt()
    {
        string saved=WtPath;
        if(IsWtCandidate(saved))return saved;
        const string registration=@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixxLabs.wt-rs";
        string location=Registry.GetValue(registration,"InstallLocation",null) as string;
        string standard=Path.Combine(Place(Folder.LocalApplicationData),@"Programs\wt-rs");
        foreach(string dir in new[]{location,standard}){
            if(String.IsNullOrWhiteSpace(dir))continue;
            string candidate=dir.Trim().Trim('"').TrimEnd('\\')+@"\wt.exe";
            if(IsWtCandidate(candidate))return candidate;
        }
        return "";
    }

    public static bool Flag(string name,bool fallback=false) {
        object val=Registry.GetValue(@"HKEY_CURRENT_USER\"+State,name,null);
        return val is int ? (int)val==1 : fallback;
    }
    public static string Current { get { return Environment.GetEnvironmentVariable("ComSpec",EnvironmentVariableTarget.User); } }
    public static bool Owns { get { return Flag("OwnsComSpec") && String.Equals(Current,Shell,StringComparison.OrdinalIgnoreCase); } }
    public static bool Installed {
        get { return String.Equals((string)Registry.GetValue(@"HKEY_CURRENT_USER\" + Key, "InstallLocation", null),Root,StringComparison.OrdinalIgnoreCase); }
    }
    public static Stream Resource(string name)
    {
        Stream stream = App.GetManifestResourceStream(name);
        if (stream == null) throw new IOException("Missing setup file " + name);
        return stream;
    }

    // Builds before 0.2.6 carry no version resource and count as older than any Setup.
    static Version FileVersion(string path)
    {
        if(!File.Exists(path))return new Version(0,0,0);
        var info=FileVersionInfo.GetVersionInfo(path);
        return new Version(info.FileMajorPart,info.FileMinorPart,info.FileBuildPart);
    }
    static bool IsNewer(string path) { return FileVersion(path)>new Version(Version); }
    // The installed shell's version when this Setup is older and will leave it in place.
    public static string NewerShell { get { return IsNewer(Shell) ? FileVersion(Shell).ToString() : null; } }

    static bool SameContent(string path,string resource)
    {
        using(var input=Resource(resource)) try {
            using(var file=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete)) {
                if(input.Length!=file.Length)return false;
                var a=new BufferedStream(input,65536);
                var b=new BufferedStream(file,65536);
                for(int x=a.ReadByte();x>=0;x=a.ReadByte())if(x!=b.ReadByte())return false;
                return true;
            }
        } catch(IOException){return false;}
    }

    // Programs can run the shell without a window, so list what to look for.
    static string Describe(string path)
    {
        var found=new List<string>();
        try {
            var names=new Dictionary<uint,string>();
            var users=new List<ManagementBaseObject>();
            using(var search=new ManagementObjectSearcher("SELECT ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine FROM Win32_Process"))
            foreach(ManagementBaseObject item in search.Get()) {
                string name=(string)item["Name"], image=(string)item["ExecutablePath"];
                names[(uint)item["ProcessId"]]=name;
                // Windows hides the path of a process with higher rights. Go by its name then.
                if(String.Equals(image??name,image==null?Path.GetFileName(path):path,StringComparison.OrdinalIgnoreCase))users.Add(item);
            }
            foreach(var item in users) {
                string parent, args=Regex.Replace((string)item["CommandLine"]??"","^\\s*(\"[^\"]*\"|\\S+)\\s*","");
                if(args.Length>60)args=args.Substring(0,57)+"...";
                string line=item["Name"]+" (process "+item["ProcessId"]+")"+(args.Length>0?" "+args:"");
                found.Add(line+(names.TryGetValue((uint)item["ParentProcessId"],out parent)?", started by "+parent:""));
            }
        } catch(ManagementException){} catch(System.Runtime.InteropServices.COMException){} catch(UnauthorizedAccessException){}
        if(found.Count==0)return "Another program is using "+path+". Close it and try again.";
        string text="Close these programs and try again. Setup will not close them for you.";
        for(int i=0;i<found.Count && i<4;i++)text+="\r\n"+found[i];
        return found.Count>4 ? text+"\r\nand "+(found.Count-4)+" more" : text;
    }

    static string leftover;
    // Windows does not delete a running program, but it can be moved out of the way.
    static void Discard(string path)
    {
        try { File.Delete(path); return; } catch(IOException){} catch(UnauthorizedAccessException){}
        if(!FromInstalled || !path.StartsWith(Setup+".",StringComparison.OrdinalIgnoreCase))return;
        leftover=path;
        string aside=Path.Combine(Path.GetTempPath(),"cmd-rs-setup-"+Guid.NewGuid().ToString("N")+".exe");
        // A move to another drive would copy the file and leave the original.
        if(!String.Equals(Path.GetPathRoot(aside),Path.GetPathRoot(path),StringComparison.OrdinalIgnoreCase))return;
        try { File.Move(path,aside); leftover=aside; } catch(IOException){} catch(UnauthorizedAccessException){}
    }

    // Call last. The system shell waits up to half a minute for this process to
    // end, then deletes its file. It never outlives that and shows no window.
    public static void RemoveLeftover()
    {
        if(leftover==null)return;
        var start=new ProcessStartInfo(Path.Combine(Environment.SystemDirectory,"cmd.exe"),
            "/d /v:off /c (for /l %i in (1,1,30) do @if exist \"%CMDRS_LEFTOVER%\" del /f /q \"%CMDRS_LEFTOVER%\" & "+
            "if exist \"%CMDRS_LEFTOVER%\" \"%SystemRoot%\\System32\\ping.exe\" -n 2 127.0.0.1) >nul 2>nul & rd \"%CMDRS_ROOT%\" 2>nul") {
            UseShellExecute=false,CreateNoWindow=true,WorkingDirectory=Environment.SystemDirectory};
        start.EnvironmentVariables["CMDRS_LEFTOVER"]=leftover;
        start.EnvironmentVariables["CMDRS_ROOT"]=Root;
        try { Process.Start(start); } catch(System.ComponentModel.Win32Exception){}
    }

    // Earlier versions left a copy in TEMP each time. One that still runs is locked and stays.
    public static void RemoveOldCopies()
    {
        try {
            foreach(string path in Directory.GetFiles(Path.GetTempPath(),"cmd-rs-setup-*.exe")) {
                if(!Regex.IsMatch(Path.GetFileName(path),"^cmd-rs-setup-[0-9a-f]{32}\\.exe$") ||
                    File.GetCreationTimeUtc(path)>DateTime.UtcNow.AddHours(-1))continue;
                try { File.Delete(path); } catch(IOException){} catch(UnauthorizedAccessException){}
            }
        } catch(IOException){} catch(UnauthorizedAccessException){}
    }

    // Backups stay on the destination volume so even a redirected desktop can be restored.
    static void Swap(string target, Action<string> create, Stack<Action> undo, List<string> backups)
    {
        string suffix = "." + Guid.NewGuid().ToString("N");
        if (File.Exists(target)) {
            string backup = target + suffix + ".old";
            File.Move(target, backup);
            undo.Push(delegate { File.Move(backup, target); });
            backups.Add(backup);
        }
        if (create == null) return;
        string temp = target + suffix + Path.GetExtension(target);
        try {
            create(temp);
            File.Move(temp, target);
            undo.Push(delegate { File.Delete(target); });
        } finally { if (File.Exists(temp)) File.Delete(temp); }
    }

    static void Shortcut(string link, string target, string args, bool want, Stack<Action> undo, List<string> backups)
    {
        if (!want && !File.Exists(link)) return;
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell", true));
        if (File.Exists(link)) {
            dynamic old = shell.CreateShortcut(link);
            if (!String.Equals(old.TargetPath, target, StringComparison.OrdinalIgnoreCase)) {
                if (!want) return;
                if (link!=Path.Combine(Menu,"cmd-rs in wt-rs.lnk") || !String.Equals(old.TargetPath,WtPath,StringComparison.OrdinalIgnoreCase))
                    throw new IOException("Another shortcut already uses " + link);
            }
        }
        Directory.CreateDirectory(Path.GetDirectoryName(link));
        Action<string> save = delegate(string path) {
            dynamic lnk = shell.CreateShortcut(path);
            lnk.TargetPath = target;
            lnk.Arguments = args;
            lnk.WorkingDirectory = Place(Folder.UserProfile);
            lnk.IconLocation = Path.Combine(Root,"cmd-rs.ico") + ",0";
            lnk.Description = "cmd-rs";
            lnk.Save();
        };
        Swap(link, want ? save : null, undo, backups);
    }

    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
    static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wparam, string lparam, uint flags, uint timeout, out IntPtr result);

    static void Snapshot(string path, Stack<Action> undo)
    {
        var original = new Dictionary<string,object>();
        using (var old = Registry.CurrentUser.OpenSubKey(path)) {
            if (old != null) foreach (string k in old.GetValueNames()) original[k] = old.GetValue(k);
        }
        undo.Push(delegate {
            Registry.CurrentUser.DeleteSubKey(path,false);
            if (original.Count > 0) using (var key = Registry.CurrentUser.CreateSubKey(path))
                foreach (var item in original) key.SetValue(item.Key,item.Value);
        });
    }

    public static void Apply(bool remove,bool desktop,bool compat,bool profile,string wt,bool account)
    {
        bool owned=Installed;
        if(remove && !owned)throw new IOException("cmd-rs is not installed for this account.");
        if(!remove && wt.Length>0 && !IsWtCandidate(wt))throw new IOException("wt-rs is unavailable. Go back to select a different copy or clear the shortcut option.");
        if(!remove && account && Current!=null && !Owns)throw new IOException("An existing account ComSpec is already set.");
        string shell=Environment.Is64BitOperatingSystem?"cmd-rs-x64.exe":"cmd-rs-x86.exe";
        // Keep a shell that updated itself, and one that this Setup would replace with the same bytes.
        bool keepShell=!remove && File.Exists(Shell) && (FromInstalled && owned || IsNewer(Shell) || SameContent(Shell,shell));
        // The other files belong to the installed Setup. An older download must not replace those either.
        bool keepRest=!remove && (FromInstalled || IsNewer(Setup));
        if(File.Exists(Shell) && !keepShell){
            try { using(File.Open(Shell,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){} }
            catch(IOException){throw new IOException(Describe(Shell));}
        }
        var undo=new Stack<Action>();
        var backups=new List<string>();
        try {
            if(!remove) Directory.CreateDirectory(Root);
            foreach(string file in Files){
                if((file=="cmd-rs.exe"?keepShell:keepRest) && File.Exists(Path.Combine(Root,file)))continue;
                string name=file=="cmd-rs.exe" ? shell : file;
                Action<string> extract=delegate(string path){
                    if(file=="cmd-rs-setup.exe")File.Copy(App.Location,path);
                    else using(var input=Resource(name))
                    using(var output=new FileStream(path,FileMode.CreateNew,FileAccess.Write))input.CopyTo(output);
                };
                Swap(Path.Combine(Root,file),remove?null:extract,undo,backups);
            }
            // Migrate the original 0.2.3 uninstaller only for a registered installation.
            if(owned &&
                ((string)Registry.GetValue(@"HKEY_CURRENT_USER\"+Key,"UninstallString","")??"").Trim('"')==Path.Combine(Root,"Uninstall.exe"))
                Swap(Path.Combine(Root,"Uninstall.exe"),null,undo,backups);
            Shortcut(Path.Combine(Menu,"cmd-rs.lnk"),Shell,"",!remove,undo,backups);
            Shortcut(Path.Combine(Menu,"Resume cmd-rs.lnk"),Shell,"--restore",!remove,undo,backups);
            Shortcut(Path.Combine(Menu,"Getting started.lnk"),Guide,"",!remove,undo,backups);
            if(desktop || Flag("Desktop"))
                Shortcut(Path.Combine(Place(Folder.DesktopDirectory),"cmd-rs.lnk"),
                    Shell,"",!remove && desktop,undo,backups);
            if(compat || Flag("Compat"))
                Shortcut(Path.Combine(Menu,"cmd-rs (CMD mode).lnk"),Shell,"/session:redirect",!remove && compat,undo,backups);
            if(wt.Length>0 || Flag("Wt"))
                Shortcut(Path.Combine(Menu,"cmd-rs in wt-rs.lnk"),!remove && wt.Length>0?wt:WtPath,
                    "-p \"cmd-rs\" -d \""+Place(Folder.UserProfile)+"\"",!remove && wt.Length>0,undo,backups);
            if((!remove && profile) || Flag("Terminal")){
                if(File.Exists(Fragment) && !Flag("Terminal"))throw new IOException("A profile already exists at "+Fragment);
                if(profile && !remove)Directory.CreateDirectory(Path.GetDirectoryName(Fragment));
                Action<string> write=delegate(string path){
                    using(var input=Resource("terminal-profile.json"))
                    using(var output=new FileStream(path,FileMode.CreateNew,FileAccess.Write))input.CopyTo(output);
                };
                Swap(Fragment,!remove && profile?write:null,undo,backups);
            }
            Snapshot(State,undo);
            Snapshot(Key,undo);
            bool wasOurs=Owns;
            if(remove){
                Registry.CurrentUser.DeleteSubKey(Key,false);
                Registry.CurrentUser.DeleteSubKey(State,false);
            } else {
                using(var state=Registry.CurrentUser.CreateSubKey(State)){
                    state.SetValue("Desktop",desktop?1:0);
                    state.SetValue("Compat",compat?1:0);
                    state.SetValue("Terminal",profile?1:0);
                    state.SetValue("Wt",wt.Length>0?1:0);
                    state.SetValue("WtPath",wt);
                    state.SetValue("OwnsComSpec",account?1:0);
                }
                using(var key=Registry.CurrentUser.CreateSubKey(Key)){
                    key.SetValue("DisplayName","cmd-rs");
                    key.SetValue("Publisher","PhoenixxLabs");
                    key.SetValue("DisplayVersion",NewerShell??Version);
                    key.SetValue("InstallLocation",Root);
                    key.SetValue("DisplayIcon",Setup+",0");
                    key.SetValue("ModifyPath","\""+Setup+"\"");
                    key.SetValue("UninstallString","\""+Setup+"\" --uninstall");
                    key.SetValue("NoRepair",1);
                    key.DeleteValue("NoModify",false);
                }
            }
            if(wasOurs!=(!remove && account)){
                using(var env=Registry.CurrentUser.CreateSubKey("Environment")){
                    if(wasOurs){
                        if(String.Equals(Current,Shell,StringComparison.OrdinalIgnoreCase))env.DeleteValue("ComSpec",false);
                    } else if(Current==null)env.SetValue("ComSpec",Shell);
                    else throw new IOException("Your account ComSpec changed. Reopen Setup.");
                }
            }
        } catch {
            bool failed = false;
            while (undo.Count>0) try { undo.Pop()(); } catch { failed=true; }
            if (failed) throw new IOException("Rollback was incomplete. Keep the .old files in the installation folder for recovery.");
            throw;
        }
        IntPtr result;
        SendMessageTimeout(new IntPtr(0xffff),0x1a,IntPtr.Zero,"Environment",2,100,out result);
        foreach (string path in backups) Discard(path);
        foreach (string dir in remove ? new[]{Menu,Path.GetDirectoryName(Fragment),Root} : new string[0]) {
            try { if (Directory.Exists(dir) && Directory.GetFileSystemEntries(dir).Length==0) Directory.Delete(dir); }
            catch (IOException) {}
        }
    }
}
