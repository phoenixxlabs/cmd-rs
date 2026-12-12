using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using Path = System.IO.Path;

internal class SetupWindow
{
    readonly Window window;
    readonly Button primary, cancel, remove;
    readonly CheckBox desktop, compat, profile, wt, account;
    bool second;
    static bool maintenance;
    string wtPath=Install.FindWt();
    bool removing, busy, done;

    T Find<T>(string name) { return (T)window.FindName(name); }
    void Text(string name, string value) { Find<TextBlock>(name).Text=value; }

    public SetupWindow(bool uninstall)
    {
        using (var stream = Install.Resource("Setup.xaml")) window = (Window)XamlReader.Load(stream);
        var panel = Find<Grid>("Panel");
        double scale=Math.Min(1,Math.Min((SystemParameters.WorkArea.Width-28)/770,(SystemParameters.WorkArea.Height-60)/504));
        panel.LayoutTransform = new ScaleTransform(scale,scale);
        using (var stream = Install.Resource("cmd-rs.ico")) {
            var icons = new IconBitmapDecoder(stream,BitmapCreateOptions.PreservePixelFormat,BitmapCacheOption.OnLoad);
            window.Icon = icons.Frames.Last();
            Find<Image>("ProductIcon").Source=icons.Frames.OrderByDescending(frame=>frame.PixelWidth).First();
        }
        var waves=Find<Canvas>("Waves");
        var ink=new LinearGradientBrush(Color.FromRgb(97,167,255),Color.FromRgb(246,117,202),0);
        for(int i=0;i<44;i++) {
            var wave=new Polyline {Stroke=ink,StrokeThickness=0.95,Opacity=0.29+0.23*Math.Sin(i*0.12)};
            for(int x=-2;x<=252;x+=2) {
                double y=220+i*2.6+60*Math.Sin(0.017*x+i*.053)+0.16*(125-x);
                wave.Points.Add(new Point(x,y));
            }
            waves.Children.Add(wave);
        }
        primary=Find<Button>("Primary");
        cancel=Find<Button>("Cancel");
        remove=Find<Button>("Remove");
        desktop=Find<CheckBox>("Desktop");
        compat=Find<CheckBox>("Compat");
        profile=Find<CheckBox>("Terminal");
        wt=Find<CheckBox>("Wt");
        account=Find<CheckBox>("DefaultShell");
        account.IsChecked=Install.Owns;
        account.IsEnabled=Install.Current==null || Install.Owns;
        if(!account.IsEnabled)Text("DefaultShellHint","Your existing account ComSpec will be preserved.");
        RefreshWt();
        Find<Button>("BrowseWt").Click+=delegate{
            var dlg=new Microsoft.Win32.OpenFileDialog {Title="Locate a portable copy of wt-rs",Filter="wt-rs (wt.exe)|wt.exe",FileName="wt.exe"};
            if(dlg.ShowDialog(window)!=true)return;
            if(!Install.IsWtCandidate(dlg.FileName)){
                MessageBox.Show(window,"Select wt.exe from wt-rs. Windows Terminal has a separate profile option.","Open in wt-rs");
                return;
            }
            wtPath=dlg.FileName;
            RefreshWt();
            wt.IsChecked=true;
        };
        Find<Hyperlink>("Guide").Click+=delegate{Process.Start(Install.Guide);};
        Find<Hyperlink>("Reference").Click+=delegate{Process.Start("https://phoenixxlabs.com/cmd-commands");};
        bool installed=Install.Installed;
        Text("Version","Version "+Install.Version+"   /   Windows "+(Environment.Is64BitOperatingSystem?"x64":"x86"));
        Text("Location",Install.Root);
        Find<TextBlock>("Location").ToolTip=Install.Root;
        if (installed) {
            Text("Heading","Manage cmd-rs");
            Text("Intro","Update or repair the shell and choose which shortcuts to keep. Your history and settings stay in place.");

            remove.Visibility=Visibility.Visible;
            desktop.IsChecked=Install.Flag("Desktop");
            compat.IsChecked=Install.Flag("Compat",true);
            profile.IsChecked=Install.Flag("Terminal");
            wt.IsChecked=Install.Flag("Wt") && wt.IsEnabled;
        }
        Find<Hyperlink>("Terms").Click+=delegate {
            string text="";
            foreach(string name in new[]{"COMMERCIAL-LICENSE.md","LICENSE"}) {
                using(var reader=new StreamReader(Install.Resource(name))) text+=reader.ReadToEnd()+"\r\n\r\n";
            }
            new Window {Owner=window,Title="cmd-rs licences",WindowStartupLocation=WindowStartupLocation.CenterOwner,
                Width=610,Height=460,Content=new TextBox {Text=text,IsReadOnly=true,TextWrapping=TextWrapping.Wrap,
                Padding=new Thickness(25),VerticalScrollBarVisibility=ScrollBarVisibility.Auto,FontSize=14}}.ShowDialog();
        };
        window.Closing+=delegate(object sender,System.ComponentModel.CancelEventArgs e){e.Cancel=busy;};
        cancel.Click+=delegate{
            if(!second || done || removing){window.Close();return;}
            second=false;
            cancel.IsCancel=true;
            cancel.Content="Cancel";
            primary.Content="Continue";
            Text("Heading",installed?"Manage cmd-rs":"Install cmd-rs");
            Text("Intro","Start in your home folder from the Start menu. Choose any additional shortcuts for your account.");
            Find<StackPanel>("Integrations").Visibility=Visibility.Collapsed;
            Find<StackPanel>("Status").Visibility=Visibility.Collapsed;
            Find<StackPanel>("Options").Visibility=Visibility.Visible;
            if(installed)remove.Visibility=Visibility.Visible;
        };
        remove.Click+=delegate{ConfirmRemoval();};
        primary.Click+=delegate{
            if(!done && !removing && !second){
                RefreshWt();
                second=true;
                cancel.IsCancel=false;
                cancel.Content="Back";
                primary.Content=installed?"Apply changes":"Install";
                remove.Visibility=Visibility.Collapsed;
                Text("Heading","Terminal integration");
                Text("Intro","Choose how to launch cmd-rs. These integrations are optional and apply only to your account.");
                Find<StackPanel>("Options").Visibility=Visibility.Collapsed;
                Find<StackPanel>("Integrations").Visibility=Visibility.Visible;
                return;
            }
            if (!done) {
                if(!removing && account.IsChecked==true && !Install.Owns &&
                    MessageBox.Show(window,"Some applications will use cmd-rs instead of Windows CMD. Sign out and back in to refresh this setting. Clear this option in Setup to undo it. Continue?",
                        "Change account ComSpec?",MessageBoxButton.YesNo,MessageBoxImage.Warning,MessageBoxResult.No)!=MessageBoxResult.Yes)return;
                Begin();return;
            }
            if (!removing) {
                try {Process.Start(new ProcessStartInfo(Install.Shell){WorkingDirectory=Environment.GetFolderPath(Environment.SpecialFolder.UserProfile)});}
                catch(Exception e){MessageBox.Show(window,e.Message,"Open cmd-rs");}
            }
            window.Close();
        };
        if(uninstall) ConfirmRemoval();
    }
    void RefreshWt()
    {
        if(!Install.IsWtCandidate(wtPath))wtPath=Install.FindWt();
        wt.IsEnabled=wtPath.Length>0;
        if(!wt.IsEnabled)wt.IsChecked=false;
        wt.ToolTip=wt.IsEnabled?wtPath:null;
        Text("WtHint",wt.IsEnabled?"wt-rs found. Add a Start menu shortcut.":"Install wt-rs or browse for a portable copy.");
    }
    void Status(string heading,string intro,string message)
    {
        Text("Heading",heading);Text("Intro",intro);Text("Message",message);
        Find<StackPanel>("Options").Visibility=Visibility.Collapsed;
        Find<StackPanel>("Integrations").Visibility=Visibility.Collapsed;
        Find<StackPanel>("Status").Visibility=Visibility.Visible;
        Find<ProgressBar>("Progress").Visibility=busy ? Visibility.Visible : Visibility.Collapsed;
        remove.Visibility=Visibility.Collapsed;
        cancel.IsEnabled=primary.IsEnabled=!busy;
    }
    void ConfirmRemoval()
    {
        removing=true;
        primary.Content="Uninstall";
        primary.IsDefault=false;
        Status("Uninstall cmd-rs?","Remove cmd-rs and its shortcuts from this account.",
            "Your history and backups will be kept. Close all cmd-rs windows before continuing.");
    }
    void Begin()
    {
        if(busy) return;
        busy=true;
        bool shortcut=desktop.IsChecked==true, cmd=compat.IsChecked==true, terminal=profile.IsChecked==true, use=account.IsChecked==true;
        string launcher=wt.IsChecked==true?wtPath:"";
        Status(removing?"Removing cmd-rs":"Setting up cmd-rs","Please keep this window open.",Install.Root);
        var worker = new Thread(delegate(){
            Exception error=null;
            try {Install.Apply(removing,shortcut,cmd,terminal,launcher,use,maintenance);} catch(Exception e){error=e;}
            window.Dispatcher.BeginInvoke(new Action(delegate{
                busy=false;
                if(error!=null) {
                    Status("Setup needs attention","Resolve the problem below and try again.",error.Message);
                    primary.Content="Try again";
                    return;
                }
                done=true;
                Status(removing?"cmd-rs removed":"cmd-rs is ready",removing?"Your settings are still available.":"Open cmd-rs from your Start menu.",
                    removing?"You can close setup now.":"Try ls -l to list files, man grep for help, or update self --check to check for updates."+
                    (terminal?" Restart Windows Terminal to find the profile.":"")+(use?" Sign out and back in to refresh ComSpec.":""));
                if(!removing)Find<TextBlock>("Help").Visibility=Visibility.Visible;
                cancel.IsCancel=true;
                primary.Content=removing?"Close":"Launch cmd-rs";
                cancel.Content="Finish";
                if(removing) cancel.Visibility=Visibility.Collapsed;
            }));
        });
        worker.SetApartmentState(ApartmentState.STA);
        worker.Start();
    }
    void Preview(string file)
    {
        var panel=Find<Grid>("Panel");
        var size=new Size(770,504);
        panel.Measure(size);panel.Arrange(new Rect(size));panel.UpdateLayout();
        var bitmap=new RenderTargetBitmap(770,504,96,96,PixelFormats.Pbgra32);
        panel.Background=window.Background;
        panel.UpdateLayout();
        bitmap.Render(panel);
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(bitmap));
        using(var output=File.Create(file))encoder.Save(output);
    }

    [STAThread]
    static int Main(string[] args)
    {
        maintenance=Array.IndexOf(args,"--maintenance")>=0;
        bool quiet=Array.IndexOf(args,"--quiet")>=0;
        bool uninstall=Array.IndexOf(args,"--uninstall")>=0;
        bool preview=args.Length==2 && args[0]=="--preview";
        try {
            // Windows locks running executable images. Do maintenance from a
            // private temporary copy so the installed copy can be replaced.
            if(String.Equals(Install.App.Location,Install.Setup,StringComparison.OrdinalIgnoreCase)){
                string temp=Path.Combine(Path.GetTempPath(),"cmd-rs-setup-"+Guid.NewGuid().ToString("N")+".exe");
                File.Copy(Install.Setup,temp);
                Process.Start(temp,(uninstall?"--uninstall ":"")+(quiet?"--quiet ":"")+
                    (Array.IndexOf(args,"--terminal")>=0?"--terminal ":"")+(Array.IndexOf(args,"--desktop")>=0?"--desktop ":"")+"--maintenance");
                return 0;
            }
            using(var gate=new Mutex(false,@"Local\PhoenixxLabs.cmd-rs.Setup")) {
                if(!gate.WaitOne(0))throw new IOException("Another instance of cmd-rs setup is already running.");
                try {
                    if(quiet) Install.Apply(uninstall,Array.IndexOf(args,"--desktop")>=0 || Install.Flag("Desktop"),
                        Install.Flag("Compat",true),Array.IndexOf(args,"--terminal")>=0 || Install.Flag("Terminal"),
                        Install.Flag("Wt")?Install.FindWt():"",Install.Owns,maintenance);
                    else {
                        var ui=new SetupWindow(uninstall);
                        if(preview)ui.Preview(args[1]);else ui.window.ShowDialog();
                    }
                } finally {gate.ReleaseMutex();}
            }
            return 0;
        } catch(Exception e) {
            if(quiet || preview) Console.Error.WriteLine(e);
            else MessageBox.Show(e.Message,"cmd-rs Setup",MessageBoxButton.OK,MessageBoxImage.Error);
            return 1;
        }
    }
}
