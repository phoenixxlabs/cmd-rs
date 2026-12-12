// Per-user setup. Only the packaged engine changes installation state.
using System;
using System.IO;
using System.Diagnostics;
using System.Reflection;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Windows.Forms;
using System.Threading.Tasks;
using Microsoft.Win32;

[assembly: AssemblyTitle("cmd-rs Setup")]
[assembly: AssemblyCompany("PhoenixxLabs")]
[assembly: AssemblyProduct("cmd-rs")]
[assembly: AssemblyVersion("APP_VERSION.0")]

sealed class Setup : Form {
    const string VersionText = "APP_VERSION";
    const string CommandGuide = "https://phoenixxlabs.com/cmd-commands";
    static readonly string Root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), @"Programs\cmd-rs");
    static readonly string Exe = Path.Combine(Root, "cmd-rs.exe");
    static readonly string Home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    const string Key = @"HKEY_CURRENT_USER\Software\PhoenixxLabs\cmd-rs";
    static readonly Color Ink = Color.FromArgb(34,35,41), Muted = Color.FromArgb(88,89,98),
        Accent = Color.FromArgb(175,56,16), Paper = Color.FromArgb(251,250,247),
        Line = Color.FromArgb(223,221,216), Orange = Color.FromArgb(255,138,81);
    static readonly string[] Names = {"Desktop shortcut", "CMD mode shortcut", "Windows Terminal profile", "Open in wt-rs", "Use cmd-rs as my account’s ComSpec"};
    static readonly string[] Notes = {
        "Open the enhanced shell in your home folder.",
        "Use a private cmd.exe for one session and its child processes.",
        "Add cmd-rs to the profile menu. Keep your existing settings.",
        "Choose wt.exe to add a launcher for the wt-rs profile.",
        "Changes which shell some apps use. May affect older scripts."
    };
    readonly Panel body = new Panel();
    readonly Button next, back;
    readonly Label[] steps = new Label[3];
    readonly bool[] choices = new bool[5];
    readonly bool custom;
    readonly bool installed = File.Exists(Exe);
    string wt = (string)Registry.GetValue(Key,"WtPath","");
    int page;
    bool busy;
    float scale;

    [STAThread]
    static int Main() {
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        try { Application.Run(new Setup()); return 0; }
        catch(Exception e) { MessageBox.Show(e.Message,"cmd-rs Setup",MessageBoxButtons.OK,MessageBoxIcon.Error); return 1; }
    }
    int U(int value) { return (int)Math.Round(value * scale); }
    Font Face(int px, bool bold) {
        return new Font(bold ? "Segoe UI Semibold" : "Segoe UI", px*scale, FontStyle.Regular, GraphicsUnit.Pixel);
    }
    T Add<T>(Control parent,T item,int x,int y,int w,int h) where T:Control {
        item.SetBounds(U(x),U(y),U(w),U(h));
        parent.Controls.Add(item);
        return item;
    }
    Label TextAt(Control p,string label,int x,int y,int w,int h,int px,Color colour,bool bold=false) {
        return Add(p,new Label{Text=label,Font=Face(px,bold),ForeColor=colour,UseMnemonic=false,BackColor=Color.Transparent},x,y,w,h);
    }
    Button ActionButton(Control p,string label,int x,int y,int w,bool primary,EventHandler click) {
        var b=Add(p,new Button{Text=label,FlatStyle=FlatStyle.Flat,Cursor=Cursors.Hand,Font=Face(14,true),
            BackColor=primary?Accent:Paper,ForeColor=primary?Color.White:Ink},x,y,w,39);
        b.FlatAppearance.BorderSize=primary?0:1;
        b.FlatAppearance.BorderColor=Color.FromArgb(194,191,184);
        b.Click+=click;
        return b;
    }
    void Link(string label,int x,int y,int width,Action action) {
        var a=Add(body,new LinkLabel{Text=label,LinkColor=Accent,ActiveLinkColor=Accent,Font=Face(13,true)},x,y,width,25);
        a.LinkClicked+=delegate { action(); };
    }
    static Stream Resource(string name) {
        return Assembly.GetExecutingAssembly().GetManifestResourceStream(name);
    }
    public Setup() {
        using(var g=CreateGraphics()) {
            var work=Screen.FromControl(this).WorkingArea;
            scale=Math.Min(g.DpiX/96f,Math.Min((work.Height-48)/574f,(work.Width-20)/818f));
        }
        AutoScaleMode=AutoScaleMode.None;
        StartPosition=FormStartPosition.CenterScreen;
        FormBorderStyle=FormBorderStyle.FixedSingle;
        MaximizeBox=false;
        Icon=Icon.ExtractAssociatedIcon(Application.ExecutablePath);
        Text="cmd-rs Setup";
        ClientSize=new Size(U(818),U(574));
        BackColor=Paper;
        var rail=Add(this,new Panel{BackColor=Ink},0,0,222,574);
        Add(rail,new PictureBox{Image=Image.FromStream(Resource("logo")),SizeMode=PictureBoxSizeMode.Zoom},22,30,41,41);
        TextAt(rail,"PhoenixxLabs",68,37,150,33,19,Color.White,true);
        TextAt(rail,"cmd-rs",24,110,180,49,35,Color.White,true);
        TextAt(rail,"Windows command shell",26,161,190,26,14,Color.FromArgb(207,205,201));
        string[] captions={"01    Options","02    Review","03    Finish"};
        for(int i=0;i<3;i++)steps[i]=TextAt(rail,captions[i],27,240+i*46,183,31,16,Color.White,true);
        TextAt(rail,"Version "+VersionText+"   /   "+(Environment.Is64BitOperatingSystem?"x64":"x86"),26,516,186,30,14,Color.FromArgb(207,205,201));
        Add(this,body,256,25,528,472);
        Add(this,new Panel{BackColor=Line},222,497,596,1);
        back=ActionButton(this,"Cancel",256,516,99,false,delegate { if(page==1)Render(0);else Close(); });
        next=ActionButton(this,"Review",625,516,159,true,Advance);
        AcceptButton=next;
        CancelButton=back;
        FormClosing+=delegate(object sender,FormClosingEventArgs e){if(busy)e.Cancel=true;};
        var current=Environment.GetEnvironmentVariable("ComSpec",EnvironmentVariableTarget.User);
        bool own=String.Equals(current,Exe,StringComparison.OrdinalIgnoreCase) && Flag("OwnsComSpec",false);
        custom=current!=null && !own;
        choices[0]=Flag("Desktop",false);
        choices[1]=Flag("Compat",true);
        choices[2]=Flag("Terminal",false);
        choices[3]=Flag("Wt",false) && File.Exists(wt);
        choices[4]=own;
        Render(0);
    }
    static bool Flag(string name,bool fallback) {
        object v=Registry.GetValue(Key,name,null);
        return v is int ? (int)v==1 : fallback;
    }
    void Title(string heading,string summary) {
        TextAt(body,heading,0,1,528,45,28,Ink,true);
        TextAt(body,summary,1,50,527,39,15,Muted);
    }
    void Render(int step) {
        page=step;
        body.SuspendLayout();
        while(body.Controls.Count>0)body.Controls[0].Dispose();
        for(int i=0;i<3;i++)steps[i].ForeColor=i==page?Orange:Color.FromArgb(197,195,195);
        next.Text=page==0?"Review options":page==1?(installed?"Apply changes":"Install cmd-rs"):"Open cmd-rs";
        back.Text=page==0?"Cancel":page==1?"Back":"Close";
        if(page==0) {
            Title(installed?"Manage cmd-rs":"Set up cmd-rs","Start menu launcher included. Choose any extras for your account.");
            for(int i=0;i<5;i++) {
                int j=i, y=90+i*66;
                var box=Add(body,new CheckBox{Text="  "+Names[i],ForeColor=Ink,Font=Face(16,true),
                    Enabled=i!=4||!custom,Checked=choices[i],Cursor=Cursors.Hand},3,y,520,27);
                var detail=TextAt(body,i==4&&custom?"Your existing custom ComSpec will be left alone.":Notes[i],27,y+29,500,24,13,Muted);
                detail.Cursor=Cursors.Hand;
                detail.Click+=delegate { if(box.Enabled)box.Checked=!box.Checked; };
                box.CheckedChanged+=delegate { choices[j]=box.Checked; };
                Add(body,new Panel{BackColor=Line},3,y+57,520,1);
            }
            TextAt(body,"wt-rs also detects the installed shell automatically.",2,430,523,30,13,Muted);
        } else if(page==1) {
            Title("Review your setup","Only your Windows account is affected. System32 and PATH stay intact.");
            TextAt(body,"Install location",1,95,525,25,15,Ink,true);
            var path=TextAt(body,Root,1,122,525,40,14,Muted);
            path.AutoEllipsis=true;
            TextAt(body,"Included",1,174,525,24,15,Ink,true);
            string summary="Start menu launcher and getting started guide";
            for(int i=0;i<5;i++)if(choices[i])summary+="\r\n"+Names[i];
            TextAt(body,summary,1,202,525,142,14,Muted);
            if(choices[4])TextAt(body,"ComSpec will point to cmd-rs.exe. Older apps may behave differently. Reopen Setup and clear the option to undo this.",1,340,524,53,14,Accent,true);
            TextAt(body,"Free for personal, non-commercial use. Paid work requires a licence.",1,402,526,28,13,Muted);
            Link("Read the licence",2,434,150,delegate {
                using(var dlg=new Form{Text="cmd-rs licence",Size=new Size(U(630),U(460)),StartPosition=FormStartPosition.CenterParent})
                using(var r=new StreamReader(Resource("licence"))) {
                    dlg.Controls.Add(new TextBox{Text=r.ReadToEnd().Replace("\r\n","\n").Replace("\n","\r\n"),Multiline=true,ReadOnly=true,ScrollBars=ScrollBars.Vertical,Font=Face(14,false),Dock=DockStyle.Fill});
                    dlg.ShowDialog(this);
                }
            });
            Link("Commercial terms",165,434,180,delegate { Process.Start("https://phoenixxlabs.com/terms"); });
        } else {
            Title("cmd-rs is ready","The Start menu launcher opens cmd-rs in your home folder.");
            var sample=Add(body,new Panel{BackColor=Ink},2,117,520,143);
            string[] cmds={"ls -l","man grep","update self --check"};
            string[] help={"List files","Read command help","Check for updates"};
            for(int i=0;i<3;i++) {
                var line=TextAt(sample,"> "+cmds[i],18,18+i*41,247,27,16,Orange);
                line.Font=new Font("Consolas",U(16),FontStyle.Regular,GraphicsUnit.Pixel);
                TextAt(sample,help[i],270,17+i*41,248,28,15,Color.White);
            }
            string ready="Restart terminal apps to discover profiles. Use the CMD mode shortcut for a private cmd.exe session.";
            if(!choices[1])ready="Restart terminal apps to discover profiles.";
            if(choices[4])ready+=" Sign out and back in to refresh your account default.";
            TextAt(body,ready,1,291,525,96,15,Muted);
            Link("Browse all commands",2,399,205,delegate { Process.Start(CommandGuide); });
            Link("Getting started",235,399,190,delegate { Process.Start(Path.Combine(Root,"Getting_started.txt")); });
        }
        body.ResumeLayout();
    }
    async void Advance(object sender,EventArgs e) {
        if(page==0) {
            if(choices[3]) {
                using(var browse=new OpenFileDialog {Title="Choose wt.exe from your wt-rs installation",Filter="wt-rs (wt.exe)|wt.exe|Programs (*.exe)|*.exe",FileName=wt,CheckFileExists=true}) {
                    if(browse.ShowDialog(this)!=DialogResult.OK)return;
                    wt=browse.FileName;
                }
            }
            Render(1);
        } else if(page==1) {
            busy=true;
            next.Enabled=back.Enabled=false;
            next.Text="Installing...";
            try {
                await Task.Run((Action)Install);
                Render(2);
            } catch(Exception error) {
                MessageBox.Show(this,error.Message,"Setup could not finish",MessageBoxButtons.OK,MessageBoxIcon.Error);
                Render(1);
            } finally {
                busy=false;
                next.Enabled=back.Enabled=true;
            }
        } else {
            try {
                Process.Start(new ProcessStartInfo(Exe){WorkingDirectory=Home,UseShellExecute=true});
                Close();
            } catch(Exception error) {MessageBox.Show(this,error.Message,"Open cmd-rs");}
        }
    }
    void Install() {
        int flags=0;
        for(int i=0;i<choices.Length;i++)if(choices[i])flags|=1<<i;
        string dir=Path.Combine(Path.GetTempPath(),"cmd-rs-"+Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        string engine=Path.Combine(dir,"install.exe");
        try {
            using(var payload=Resource("engine"))
            using(var file=new FileStream(engine,FileMode.CreateNew,FileAccess.Write,FileShare.None))payload.CopyTo(file);
            var start=new ProcessStartInfo(engine,"/S /Options="+flags){UseShellExecute=false,WorkingDirectory=dir};
            start.EnvironmentVariables["CMDRS_SETUP_TERMINAL"]=wt??"";
            using(var proc=Process.Start(start)){
                proc.WaitForExit();
                if(proc.ExitCode!=0||!File.Exists(Exe))throw new IOException("Close cmd-rs windows and retry. Check that your account can write to "+Root);
            }
            string menu=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs),"cmd-rs");
            string desktop=Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
            string fragment=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                @"Microsoft\Windows Terminal\Fragments\PhoenixxLabs.cmd-rs\cmd-rs.json");
            if(!File.Exists(Path.Combine(menu,"cmd-rs.lnk")) || !File.Exists(Path.Combine(Root,"Uninstall.exe"))
                || !File.Exists(Path.Combine(Root,"Getting_started.txt"))
                || (choices[0] && !File.Exists(Path.Combine(desktop,"cmd-rs.lnk")))
                || (choices[1] && !File.Exists(Path.Combine(menu,"cmd-rs (CMD mode).lnk")))
                || (choices[2] && !File.Exists(fragment))
                || (choices[3] && !File.Exists(Path.Combine(menu,"cmd-rs in wt-rs.lnk"))))
                throw new IOException("A shortcut or profile could not be created. Check folder access and run Setup again.");
            if(choices[4]!=Flag("OwnsComSpec",false) ||
                (choices[4] && !String.Equals(Environment.GetEnvironmentVariable("ComSpec",EnvironmentVariableTarget.User),Exe,StringComparison.OrdinalIgnoreCase)))throw new IOException("Could not apply your ComSpec choice. Reopen Setup to review it.");
        } finally {
            try{File.Delete(engine);Directory.Delete(dir);}catch(IOException){}
        }
    }
}
