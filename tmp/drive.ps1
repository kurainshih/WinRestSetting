param([string]$exe,[string]$out,[string]$pics)
$ErrorActionPreference='Continue'
New-Item -ItemType Directory -Force $out | Out-Null
Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type @"
using System;using System.Text;using System.Collections.Generic;using System.Runtime.InteropServices;
public class W{
 public delegate bool P(IntPtr h,IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(P p,IntPtr l);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] static extern void mouse_event(uint f,uint x,uint y,uint d,UIntPtr e);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public struct R{public int l,t,r,b;}
 public static List<string> List(uint pid){var o=new List<string>();EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);var s=new StringBuilder(300);GetWindowText(h,s,300);o.Add(h+"|"+r.l+"|"+r.t+"|"+(r.r-r.l)+"|"+(r.b-r.t)+"|"+s);}return true;},IntPtr.Zero);return o;}
 public static void Down(int x,int y){SetCursorPos(x,y);System.Threading.Thread.Sleep(200);mouse_event(2,0,0,0,UIntPtr.Zero);System.Threading.Thread.Sleep(60);}
 public static void Up(){mouse_event(4,0,0,0,UIntPtr.Zero);}
 public static void RClick(int x,int y){SetCursorPos(x,y);System.Threading.Thread.Sleep(300);mouse_event(8,0,0,0,UIntPtr.Zero);System.Threading.Thread.Sleep(60);mouse_event(16,0,0,0,UIntPtr.Zero);}
 public static void Click(int x,int y){Down(x,y);Up();}
 public static void Move(int x,int y){SetCursorPos(x,y);}
 public static void Wheel(int d){mouse_event(0x800,0,0,unchecked((uint)d),UIntPtr.Zero);}
}
[ComImport,Guid("973810ae-9599-4b88-9e4d-6ee98c9552da"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface IEnumAssocHandlers{[PreserveSig] int Next(uint c,[Out,MarshalAs(UnmanagedType.LPArray,SizeParamIndex=0)] IAssocHandler[] h,out uint n);}
[ComImport,Guid("f04061ac-1659-4a3f-a954-775aa57fc083"),InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface IAssocHandler{void GetName([MarshalAs(UnmanagedType.LPWStr)] out string n);void GetUIName([MarshalAs(UnmanagedType.LPWStr)] out string n);}
public class A{
 [DllImport("shell32.dll",CharSet=CharSet.Unicode)] static extern int SHAssocEnumHandlers(string ext,int f,out IEnumAssocHandlers e);
 public static List<string> List(string ext){var o=new List<string>();IEnumAssocHandlers e;if(SHAssocEnumHandlers(ext,0,out e)!=0)return o;var h=new IAssocHandler[1];uint n;while(e.Next(1,h,out n)==0&&n==1){string a,b;h[0].GetName(out a);h[0].GetUIName(out b);o.Add(b+" <"+a+">");}return o;}
}
"@
[W]::SetProcessDPIAware() | Out-Null
function Shot($n){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $i.Save("$out\$n.png"); $g.Dispose(); $i.Dispose() }
function Wins(){ [W]::List([uint32]$script:p.Id) }
function Note($n){ $script:p.Refresh(); "$n | $((Wins) -join ' ; ') | $([int]($script:p.WorkingSet64/1MB)) MB"; Shot $n }
function Keys($k,$ms=700){ [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds $ms }
function View($name,$file){ $script:p=Start-Process $exe -ArgumentList @('--view',"`"$file`"") -PassThru -RedirectStandardError "$out\$name.err"
  $t=Get-Date; while(((Get-Date)-$t).TotalSeconds -lt 20 -and -not (Wins)){ Start-Sleep -Milliseconds 50 }; "$name window after $([int]((Get-Date)-$t).TotalMilliseconds) ms"; Start-Sleep 3 }
function Stop(){ Stop-Process -Id $script:p.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1 }
function Rect(){ @(Wins)[0].Split('|') }
Set-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize AppsUseLightTheme 0 -Type DWord
# --- 看圖視窗 ---
View 'v01-open' "$pics\IMG_1.jpg"; Note 'v01-open'
$r=Rect; $x=[int]$r[1]; $y=[int]$r[2]; $w=[int]$r[3]; $h=[int]$r[4]; $cx=$x+[int]($w/2); $cy=$y+[int]($h/2)
Keys 'i' 1200; Note 'v02-info'; Keys 'i'
[W]::Move($cx+100,$cy-60); 1..8 | % { [W]::Wheel(120); Start-Sleep -Milliseconds 60 }; Start-Sleep 3; Note 'v03-wheel-zoom'
[W]::Down($cx,$cy); 1..10 | % { [W]::Move($cx-$_*20,$cy-$_*10); Start-Sleep -Milliseconds 20 }; [W]::Up(); Start-Sleep -Milliseconds 500; Note 'v04-dragged'
Keys '2' 2500; Note 'v05-actual'; Keys '1'
Keys 'r' 900; Note 'v06-rotated'
Keys '{RIGHT}' 1000; Note 'v07-next'
Keys '{RIGHT}' 1000; Note 'v08-exif-orientation'
1..40 | % { [System.Windows.Forms.SendKeys]::SendWait('{RIGHT}{LEFT}') }; Start-Sleep 2; Note 'v09-after-80-steps'
Keys '{HOME}' 1200; Note 'v10-gif-a'; Start-Sleep -Milliseconds 700; Note 'v11-gif-b'
Keys ' ' 500; Note 'v12-gif-paused-a'; Start-Sleep 1; Note 'v13-gif-paused-b'
Keys '{F11}' 1500; [W]::Move($cx,$cy); Start-Sleep -Milliseconds 300; Note 'v14-fullscreen'; Start-Sleep 3; Note 'v15-fullscreen-idle'
Keys '{ESC}' 1500; Note 'v16-back'
Keys '^o' 2500; Note 'v17-dialog'; Keys '{ESC}' 800
Keys '^+o' 2500; Note 'v18-folder-dialog'; Keys '{ESC}' 800
Keys '{END}' 3000; Note 'v19-huge'
Stop
View 'v20-unicode' "$pics\資料夾 一\風景 圖.jpg"; Note 'v20-unicode'
Set-Content "$pics\資料夾 一\新增 2.svg" '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="30" fill="#4cc2ff"/></svg>'
Keys '{F5}' 1500; Note 'v21-reloaded'; Stop
View 'v22-broken' "$pics\broken.jpg"; Note 'v22-broken'; Stop
View 'v23-folder' "$pics"; Note 'v23-folder'; Stop
$script:p=Start-Process $exe -ArgumentList "`"$pics\logo.svg`"" -PassThru; Start-Sleep 4; Note 'v24-dropped-on-exe'; Stop
$script:p=Start-Process $exe -ArgumentList '--view' -PassThru; Start-Sleep 3; Note 'v25-empty'; Stop
# --- 設定頁、開啟檔案清單 ---
"before: $(([A]::List('.png')) -join ', ')"
$uc='HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.png\UserChoice'
"default before: $((Get-ItemProperty $uc -ErrorAction SilentlyContinue).ProgId)"
$env:WINREST_PAGE='viewer'; $script:p=Start-Process $exe -PassThru; Start-Sleep 7; $env:WINREST_PAGE=$null; Note 's01-page'
$r=@(Wins | ? { ([int]$_.Split('|')[3]) -gt 700 })[0].Split('|'); $x=[int]$r[1]; $y=[int]$r[2]; $w=[int]$r[3]
[W]::Click($x+$w-85,$y+336); Start-Sleep 2; Note 's02-registered'
"after: $(([A]::List('.png')) -join ', ')"
"default after: $((Get-ItemProperty $uc -ErrorAction SilentlyContinue).ProgId)"
$cmd=(Get-ItemProperty 'HKCU:\Software\Classes\WinRestSetting.Image\shell\open\command' -ErrorAction SilentlyContinue).'(default)'; "command: $cmd"
if($cmd){ $m=[regex]::Match($cmd,'^"([^"]+)" (.*)$'); Start-Process $m.Groups[1].Value -ArgumentList $m.Groups[2].Value.Replace('%1',"$pics\資料夾 一\風景 圖.jpg"); Start-Sleep 4; Shot 's03-opened-by-command'
 Get-CimInstance Win32_Process -Filter "name='win-rest-setting.exe'" | % { "proc $($_.ProcessId): $($_.CommandLine)" }
 Get-Process win-rest-setting | ? { $_.Id -ne $script:p.Id } | Stop-Process -Force; Start-Sleep 1 }
[W]::Click($x+$w-105,$y+205); Start-Sleep 4; Shot 's04-launched-from-page'
Get-Process win-rest-setting | % { "running $($_.Id) $($_.MainWindowTitle)" }
# 看圖程序被強制結束，主程式還在。
Get-Process win-rest-setting | ? { $_.Id -ne $script:p.Id } | Stop-Process -Force; Start-Sleep 1
"main alive: $(-not $script:p.HasExited)"
[W]::Click($x+$w-85,$y+336); Start-Sleep 2; Note 's05-unregistered'
"removed: $(([A]::List('.png')) -join ', ')"
[W]::RClick(740,744); Start-Sleep 2; Shot 's06-taskbar-menu'
Keys '{UP}{UP}{UP}{UP}{UP}' 600; Shot 's07-menu-item'; Keys '{ENTER}' 3500; Shot 's08-after-menu'
Get-CimInstance Win32_Process -Filter "name='win-rest-setting.exe'" | % { "proc $($_.ProcessId): $($_.CommandLine)" }
Get-Process win-rest-setting | ? { $_.Id -ne $script:p.Id } | Stop-Process -Force
"left: $(Test-Path HKCU:\Software\Classes\WinRestSetting.Image) $(Test-Path HKCU:\Software\WinRestSetting)"
Stop
Set-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize AppsUseLightTheme 1 -Type DWord
View 'v30-light' "$pics\IMG_2.jpg"; Keys 'i' 1200; Note 'v30-light'; Stop
Set-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize AppsUseLightTheme 0 -Type DWord
Set-DisplayResolution -Width 1600 -Height 900 -Force; Start-Sleep 3
View 'v31-large' "$pics\IMG_1.jpg"; Note 'v31-large'; Keys 'i' 1200; Note 'v32-large-info'; Stop
Get-ChildItem "$out\*.err" | ? Length -gt 0 | % { "== $($_.Name)"; Get-Content $_ | Select-Object -First 15 }
