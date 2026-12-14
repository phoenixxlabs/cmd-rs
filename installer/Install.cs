using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using Microsoft.Win32;
using Folder = System.Environment.SpecialFolder;

[assembly: AssemblyTitle("cmd-rs Setup")]
[assembly: AssemblyCompany("PhoenixxLabs")]
[assembly: AssemblyProduct("cmd-rs")]

internal static class Install
{
    public static readonly Assembly App = Assembly.GetExecutingAssembly();
    public static readonly string Version = App.GetName().Version.ToString(3);
    public static readonly string Root = Path.Combine(Environment.GetFolderPath(Folder.LocalApplicationData), @"Programs\cmd-rs");
    public static readonly string Shell = Path.Combine(Root, "cmd-rs.exe");
    public static readonly string Setup = Path.Combine(Root, "cmd-rs-setup.exe");
    public static readonly string Guide = Path.Combine(Root,"Getting_started.txt");
    public static readonly string Fragment = Path.Combine(Environment.GetFolderPath(Folder.LocalApplicationData),
        @"Microsoft\Windows Terminal\Fragments\PhoenixxLabs.cmd-rs\cmd-rs.json");
    static readonly string Menu = Path.Combine(Environment.GetFolderPath(Folder.Programs),"cmd-rs");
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
        string standard=Path.Combine(Environment.GetFolderPath(Folder.LocalApplicationData),@"Programs\wt-rs");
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
            lnk.WorkingDirectory = Environment.GetFolderPath(Folder.UserProfile);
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

    public static void Apply(bool remove,bool desktop,bool compat,bool profile,string wt,bool account,bool maintenance)
    {
        bool owned=Installed;
        if(remove && !owned)throw new IOException("cmd-rs is not installed for this account.");
        if(!remove && wt.Length>0 && !IsWtCandidate(wt))throw new IOException("wt-rs is unavailable. Go back to select a different copy or clear the shortcut option.");
        if(!remove && account && Current!=null && !Owns)throw new IOException("An existing account ComSpec is already set.");
        if(File.Exists(Shell)){
            try { using(File.Open(Shell,FileMode.Open,FileAccess.ReadWrite,FileShare.None)){} }
            catch(IOException){throw new IOException("Close cmd-rs windows and try again. Setup will not close your sessions.");}
        }
        var undo=new Stack<Action>();
        var backups=new List<string>();
        try {
            if(!remove) Directory.CreateDirectory(Root);
            foreach(string file in Files){
                // Managing an existing install must not undo an in-shell update.
                if(maintenance && owned && !remove && file=="cmd-rs.exe" && File.Exists(Shell))continue;
                string name=file=="cmd-rs.exe" ? (Environment.Is64BitOperatingSystem?"cmd-rs-x64.exe":"cmd-rs-x86.exe") : file;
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
                Shortcut(Path.Combine(Environment.GetFolderPath(Folder.DesktopDirectory,Environment.SpecialFolderOption.DoNotVerify),"cmd-rs.lnk"),
                    Shell,"",!remove && desktop,undo,backups);
            if(compat || Flag("Compat"))
                Shortcut(Path.Combine(Menu,"cmd-rs (CMD mode).lnk"),Shell,"/session:redirect",!remove && compat,undo,backups);
            if(wt.Length>0 || Flag("Wt"))
                Shortcut(Path.Combine(Menu,"cmd-rs in wt-rs.lnk"),!remove && wt.Length>0?wt:WtPath,
                    "-p \"cmd-rs\" -d \""+Environment.GetFolderPath(Folder.UserProfile)+"\"",!remove && wt.Length>0,undo,backups);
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
                    key.SetValue("DisplayVersion",Version);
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
        foreach (string path in backups) try { File.Delete(path); } catch (IOException) {}
        foreach (string dir in remove ? new[]{Menu,Path.GetDirectoryName(Fragment),Root} : new string[0]) {
            try { if (Directory.Exists(dir) && Directory.GetFileSystemEntries(dir).Length==0) Directory.Delete(dir); }
            catch (IOException) {}
        }
    }
}
