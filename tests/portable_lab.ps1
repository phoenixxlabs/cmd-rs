$ErrorActionPreference='Stop'
if (!(Test-Path 'C:\Portable\jdk.tar') -or !(Test-Path 'C:\Input\tag.txt') -or
    [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces().Where({$_.NetworkInterfaceType -ne 'Loopback'}).Count) {throw 'Requires offline lab'}
$root=Join-Path $env:TEMP ('Application Lab '+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $root,"$root\jdk"|Out-Null
Set-Location -LiteralPath $root
if(!(Test-Path .\jdk\bin\javac.exe)){
    tar.exe -xf C:\Portable\jdk.tar -C .\jdk
    if($LASTEXITCODE){throw 'JDK extraction'}
}
$env:Path="$root\jdk\bin;C:\Portable;$env:Path"
$env:DENO_NO_UPDATE_CHECK='1'
$env:NO_COLOR='1'
$env:JAVA_HOME="$root\jdk"
$cases=[ordered]@{
    'sqlite-seed'=@('sqlite3.exe "test & data.db" "create table t(k integer, v text); insert into t values(17,''tea & cake''); select v from t;"',0,'tea & cake')
    'sqlite-pipe'=@('echo select sum(k) from t; | sqlite3.exe "test & data.db"',0,'17')
    'sqlite-dump'=@('sqlite3.exe "test & data.db" .dump > "restore & me.sql" && sqlite3.exe second.db < "restore & me.sql" && sqlite3.exe second.db "select count(*) from t;"',0,'1')
    'sqlite-error'=@('sqlite3.exe second.db "select * from missing;" 2> query.err',1,'')
    'search-error'=@('rg.exe --no-heading --no-filename -o "no such table: missing" query.err',0,'no such table: missing')
    'search-miss'=@('rg.exe --quiet absent query.err',1,'')
    'ruff-check'=@('ruff.exe check --no-cache bad.py > lint.txt',1,'')
    'ruff-fix'=@('ruff.exe check --no-cache --fix bad.py && ruff.exe format --no-cache bad.py && type bad.py',0,'x = 1')
    'ruff-format'=@('ruff.exe format --check --no-cache bad.py',0,'1 file already formatted')
    'deno-args'=@('deno.exe run --no-config --cached-only args.js "two words" "x&y" "" "z|w"',0,'["two words","x&y","","z|w"]')
    'deno-child'=@('deno.exe run --no-config --cached-only --allow-run child.js',23,'child ok')
    'javac'=@('javac.exe -d . Probe.java && echo compiled',0,'compiled')
    'java-args'=@('java.exe -cp . Probe "a&b" "" "two words"',0,'a&b::two words')
    'java-jar'=@('jar.exe --create --file "test & app.jar" --main-class Probe Probe.class && java.exe -jar "test & app.jar" "x|y" "a > b"',0,'x|y:a > b')
    'java-child'=@('java.exe -cp . Probe',29,'from-java')
    'ffmpeg-create'=@('ffmpeg.exe -nostdin -v error -f lavfi -i sine=frequency=440:duration=1 -y "sound & test.wav" && echo created',0,'created')
    'ffprobe-info'=@('ffprobe.exe -v error -show_entries stream=sample_rate -of csv=p=0 "sound & test.wav"',0,'44100')
    'ffmpeg-pipe'=@('ffmpeg.exe -v error -i "sound & test.wav" -f wav - | ffprobe.exe -v error -show_entries stream=codec_name -of csv=p=0 -',0,'pcm_s16le')
    'ffmpeg-redirect'=@('ffmpeg.exe -v error -i "sound & test.wav" -f wav - > streamed.wav && ffprobe.exe -v error -show_entries stream=sample_rate -of csv=p=0 streamed.wav',0,'44100')
    'ffmpeg-error'=@('ffmpeg.exe -v error -i missing.wav -f null - 2> transcode.err || echo rejected',-2,'rejected')
    'ffmpeg-roundtrip'=@('ffmpeg.exe -v error -i streamed.wav -f s16le a.raw && ffmpeg.exe -v error -i "sound & test.wav" -f s16le b.raw && fc.exe /b a.raw b.raw >nul && echo same',0,'same')
    'sqlite-for'=@('for /f "tokens=1,2 delims=|" %%G in (''sqlite3.exe second.db "select k,v from t;"'') do @echo %%G:%%H',0,'17:tea & cake')
    'java-argfile'=@('echo -cp . Probe "from file" > "args here.txt" && java.exe "@args here.txt"',0,'from file')
    'jar-list'=@('jar.exe tf "test & app.jar" | rg.exe -F "Probe.class"',0,'Probe.class')
    'deno-pipe'=@('echo test|deno.exe eval --no-config "console.log((await new Response(Deno.stdin.readable).text()).trim().toUpperCase())"',0,'TEST')
    'deno-status'=@('deno.exe eval --no-config "Deno.exit(137)"',137,'')
}
foreach ($dir in 'System32','SysWOW64') {
    $shell="C:\Windows\$dir\cmd.exe"
    $work=Join-Path $root "$dir & work"
    New-Item -ItemType Directory $work|Out-Null
    Set-Location -LiteralPath $work
    @'
import sys
x=1
'@ | Set-Content -Encoding ascii bad.py
    'console.log(JSON.stringify(Deno.args))' | Set-Content -Encoding ascii args.js
    @'
const p = new Deno.Command("cmd.exe", {args:["/d","/c","echo child ok&exit /b 23"],stdout:"inherit"}).spawn()
Deno.exit((await p.status).code)
'@ | Set-Content -Encoding ascii child.js
    @'
public class Probe {
    public static void main(String[] args) throws Exception {
        if(args.length>0) { System.out.println(String.join(":",args)); return; }
        System.exit(new ProcessBuilder("cmd.exe","/d","/c","echo from-java&exit /b 29").inheritIO().start().waitFor());
    }
}
'@ | Set-Content -Encoding ascii Probe.java
    foreach($key in $cases.Keys){
        $cmd,$expected,$match=$cases[$key]
        @('@echo off',$cmd,'exit /b %errorlevel%')|Set-Content -Encoding ascii run.cmd
        $start=New-Object Diagnostics.ProcessStartInfo
        $start.FileName=$shell
        $start.WorkingDirectory=$work
        $start.UseShellExecute=$false
        $start.CreateNoWindow=$true
        $start.RedirectStandardOutput=$true
        $start.RedirectStandardError=$true
        $start.Arguments='/d /c run.cmd'
        $proc=[Diagnostics.Process]::Start($start)
        $stdout=$proc.StandardOutput.ReadToEndAsync()
        $stderr=$proc.StandardError.ReadToEndAsync()
        if(!$proc.WaitForExit(45000)){throw "Timeout $key"}
        $text=$stdout.Result.Trim()
        $ok=$proc.ExitCode -eq $expected -and (!$match -or $text.EndsWith($match))
        [ordered]@{shell=$dir;test=$key;exit=$proc.ExitCode;ok=$ok;stdout=$text;stderr=$stderr.Result.Trim()}|ConvertTo-Json -Compress
    }
}
