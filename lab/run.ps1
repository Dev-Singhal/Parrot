$ErrorActionPreference='Continue'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
Add-Type @"
using System;using System.Runtime.InteropServices;
public class U{[DllImport("user32.dll")]public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();[DllImport("user32.dll")]public static extern bool SystemParametersInfo(int a,int b,IntPtr c,int d);[DllImport("user32.dll",EntryPoint="SystemParametersInfo")]public static extern bool SpiGet(int a,int b,ref int c,int d);}
"@
[U]::SetProcessDPIAware()|Out-Null
$v=0;[U]::SpiGet(0x1042,0,[ref]$v,0)|Out-Null;"animations before: $v";[U]::SystemParametersInfo(0x1043,0,[IntPtr]1,3)|Out-Null;[U]::SpiGet(0x1042,0,[ref]$v,0)|Out-Null;"animations after: $v"
function Click($x,$y){[U]::SetCursorPos($x,$y)|Out-Null;[U]::mouse_event(2,0,0,0,0);[U]::mouse_event(4,0,0,0,0);Start-Sleep -m 500}
@"
<!doctype html><meta charset=utf-8><body style='margin:0;font:16px Segoe UI;background:#fff'><textarea style='position:fixed;left:60px;top:40px;width:620px;height:150px;font:17px Segoe UI;padding:14px'></textarea><div contenteditable style='position:fixed;left:60px;top:260px;width:420px;min-height:40px;border:1px solid #888;padding:10px;line-height:1.5'></div><div contenteditable style='position:fixed;left:520px;bottom:140px;width:360px;min-height:22px;border-radius:12px;background:#17191c;color:#eee;padding:12px'></div>
"@ | Out-File page.html -Encoding utf8
$page="file:///$($PWD.Path -replace '\\','/')/page.html"
$p=Start-Process "$env:CARGO_TARGET_DIR\debug\parrot.exe" -PassThru -WorkingDirectory $PWD; Start-Sleep 12
"parrot alive: $(-not $p.HasExited)"
function Say($name,$text){ Remove-Item done.txt -EA 0
 $ff=Start-Process ffmpeg "-y -loglevel error -f gdigrab -framerate 60 -draw_mouse 0 -i desktop -t 4.6 -c:v libx264 -preset ultrafast -crf 14 -pix_fmt yuv420p $name.mp4" -PassThru -NoNewWindow
 Start-Sleep -m 900; [IO.File]::WriteAllText("$PWD\go.txt",$text)
 for($i=0;$i -lt 160 -and -not (Test-Path done.txt);$i++){Start-Sleep -m 50}; $ff.WaitForExit() }
Start-Process "$env:ProgramFiles\Google\Chrome\Application\chrome.exe" @('--no-first-run','--no-default-browser-check',"--user-data-dir=$PWD\cp",'--window-position=0,0','--window-size=1000,720',"--app=$page"); Start-Sleep 9
Click 300 170; Say 'warm' 'Hello there,'; Say 'one' 'can we test the new flow on Monday?'
Click 300 315; Say 'many' "I'll bring five users and we can go through the whole thing together, then decide what to fix first before the launch."
Say 'more' 'And someone please book the big room for the afternoon.'
Click 700 530; Say 'grow' 'Bhai train late hai, tum log shuru karo. Mere liye ek dosa bacha lena, seedha station se aa raha hoon.'
Get-Process chrome -EA 0|Stop-Process -Force; Start-Process notepad; Start-Sleep 5; Say 'notepad' 'This one is in Notepad and it works too.'
"=== LOG"; Get-Content lab.log; Get-ChildItem "$env:LOCALAPPDATA\com.devsinghal.parrot" -Filter parrot*.log -Recurse | % { Get-Content $_.FullName -Tail 6 | % { "plog $_" } }
"parrot alive: $(-not $p.HasExited)"
foreach($n in 'one','many','more','grow','notepad'){
 # when does the flight start? grab the 1.3s around it as a sheet
 & ffmpeg -y -loglevel error -ss 2.6 -i "$n.mp4" -vf "fps=15,scale=480:-2,tile=5x4" -frames:v 1 -q:v 6 "$n.jpg"
 $b=[Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\$n.jpg")); "IMG $n $($b.Length)"
 for($i=0;$i -lt $b.Length;$i+=4000){"B64 $n "+$b.Substring($i,[Math]::Min(4000,$b.Length-$i))}
}
exit 0
