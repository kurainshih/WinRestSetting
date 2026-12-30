param([string]$exe,[string]$out,[string]$suite)
$ErrorActionPreference='Continue'
if(-not (Test-Path $exe)){ 'no exe, skipped'; exit 0 }
Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type @"
using System;using System.Text;using System.Threading;using System.Diagnostics;using System.Collections.Generic;using System.Runtime.InteropServices;
public class W{
 public delegate bool P(IntPtr h,IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(P p,IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w,P p,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string c,string t);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] static extern void mouse_event(uint f,uint x,uint y,uint d,UIntPtr e);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public struct R{public int l,t,r,b;}
 static string Cls(IntPtr h){var s=new StringBuilder(200);GetClassName(h,s,200);return s.ToString();}
 public static List<string> Bar(uint pid){var o=new List<string>();EnumChildWindows(FindWindow("Shell_TrayWnd",null),(h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);if(r.r>r.l)o.Add(r.l+"|"+r.t+"|"+(r.r-r.l)+"|"+(r.b-r.t));}return true;},IntPtr.Zero);return o;}
 // 我們的面板：寬 360 上下的頂層視窗
 public static string Panel(uint pid){string o="";EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);if(r.r-r.l>300&&r.b-r.t>60)o+="["+h+" "+(r.r-r.l)+"x"+(r.b-r.t)+"]";}return true;},IntPtr.Zero);return o;}
 [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a,uint b,bool on);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
 public static void Steal(){uint p;IntPtr n=FindWindow("Notepad",null);uint t=GetWindowThreadProcessId(GetForegroundWindow(),out p),me=GetCurrentThreadId();Mark("steal");AttachThreadInput(me,t,true);SetForegroundWindow(n);AttachThreadInput(me,t,false);Mark("stolen -> "+Cls(GetForegroundWindow()));}
 static Stopwatch sw=new Stopwatch();static List<string> log=new List<string>();static volatile bool on;static Thread t;
 public static void Mark(string s){lock(log)log.Add("      "+sw.ElapsedMilliseconds.ToString().PadLeft(6)+" ms  "+s);}
 public static void Start(uint pid){log.Clear();sw.Restart();on=true;t=new Thread(()=>{string lf=null,lp=null;while(on){IntPtr f=GetForegroundWindow();uint p;GetWindowThreadProcessId(f,out p);string n="-";try{n=Process.GetProcessById((int)p).ProcessName;}catch{}string a="foreground "+n+" "+Cls(f)+" "+f;if(a!=lf){Mark(a);lf=a;}string b=Panel(pid);if(b!=lp){Mark("panel "+(b==""?"none":b));lp=b;}Thread.Sleep(2);}});t.Start();}
 public static string Stop(){on=false;t.Join();return String.Join("\n",log);}
 public static void Move(int x,int y){SetCursorPos(x,y);}
 public static void Click(int x,int y,int hold){SetCursorPos(x,y);Thread.Sleep(200);Mark("mouse down "+x+","+y);mouse_event(2u,0,0,0,UIntPtr.Zero);Thread.Sleep(hold);mouse_event(4u,0,0,0,UIntPtr.Zero);Mark("mouse up");}
}
"@
[W]::SetProcessDPIAware() | Out-Null
function Shot($n){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $g.Dispose(); $i.Save("$out\$n.png"); $i.Dispose() }
function Check($what,$ok){ if($ok){"PASS $what"}else{"FAIL $what"; $script:failed=$true} }
function Up(){ [W]::Panel([uint32]$p.Id) -ne '' }
function Esc(){ [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 700 }
function App(){ [W]::Click(140,450,60); Start-Sleep -Milliseconds 600 }   # 點記事本：關掉所有跳窗，前景是一般程式
function Btn($k){ $r=$bar; $dx=@{speed=20;volume=[int]$r[2]-40;display=[int]$r[2]-12}[$k]; @(([int]$r[0]+$dx),([int]$r[1]+[int]([int]$r[3]/2))) }
"display $([System.Windows.Forms.Screen]::PrimaryScreen.Bounds)  $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)"
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 1
Start-Process notepad; Start-Sleep 4
if($suite -eq 'tray'){ New-Item -ItemType Directory -Force "$env:APPDATA\WinRestSetting" | Out-Null; [IO.File]::WriteAllText("$env:APPDATA\WinRestSetting\settings.json",'{"net_speed_taskbar":false,"tray_hint_shown":true}') }
$p=Start-Process $exe -PassThru; $t=0; while([W]::Bar([uint32]$p.Id).Count -eq 0 -and $t++ -lt 30){ Start-Sleep -Milliseconds 250 }; Start-Sleep 4
$bar=if($suite -ne "tray"){ [W]::Bar([uint32]$p.Id)[0].Split("|") }; "bar $bar"
Shot "00-$suite"
$flyouts=[ordered]@{ none=$null; sound=@(894,744); clock=@(950,744); start=@(265,744); overflow=@(805,744) }
if($suite -eq 'open'){
foreach($f in $flyouts.Keys){ foreach($k in 'volume','display','speed'){ foreach($c in @(@(1200,60),@(1200,10),@(100,60))){
  if($f -eq 'none' -and $c[0] -eq 100){ continue }
  Esc; App; $b=Btn $k
  [W]::Start([uint32]$p.Id)
  if($flyouts[$f]){ [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep -Milliseconds $c[0]; if($k -eq 'volume' -and $c[1] -eq 60 -and $c[0] -gt 1000){ Shot "$f-1-windows" } }
  [W]::Click($b[0],$b[1],$c[1]); Start-Sleep -Milliseconds 1800
  $ok=Up; if($c[0] -gt 1000 -and $c[1] -eq 60){ Shot "$f-2-$k" }; $log=[W]::Stop()
  Check "$f(wait $($c[0]), hold $($c[1])) -> $k : panel stays open" $ok; $log
  if($f -eq 'overflow' -and $c[1] -eq 60 -and $c[0] -gt 1000){
    Esc; App; [W]::Start([uint32]$p.Id); [W]::Click(805,744,60); Start-Sleep 1; [W]::Click($b[0],$b[1],60); foreach($s in 1..12){ [W]::Move([int]($b[0]+($s*8)),[int]($b[1]-($s*10))); Start-Sleep -Milliseconds 10 }; Start-Sleep 1; $ok=Up; $log=[W]::Stop()
    Check "$f -> $k : stays open while the mouse moves onto it" $ok; $log
  }
  if($f -eq 'overflow' -and $c[0] -gt 1000){
    if(-not $ok){ [W]::Click($b[0],$b[1],60); Start-Sleep 1; Check "$f -> $k : second click opens" (Up) }
    [W]::Start([uint32]$p.Id); [W]::Click(140,450,60); Start-Sleep 1; $now=Up; $log=[W]::Stop(); Check "$f -> $k : click outside then closes" ($ok -and -not $now); $log
  }
}}}}
if($suite -eq 'tray'){
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$A=[System.Windows.Automation.AutomationElement]
function Icon($name){ $w=$A::RootElement.FindFirst('Children',(New-Object System.Windows.Automation.PropertyCondition($A::ClassNameProperty,'TopLevelWindowForOverflowXamlIsland'))); if(-not $w){ return }; foreach($e in $w.FindAll('Descendants',[System.Windows.Automation.Condition]::TrueCondition)){ if($e.Current.Name -like "$name*"){ $r=$e.Current.BoundingRectangle; if($r.Width -gt 0){ return @([int]($r.X+$r.Width/2),[int]($r.Y+$r.Height/2)) } } } }
foreach($n in '音量','螢幕亮度'){ foreach($i in 1,2){
  Esc; App; [W]::Click(805,744,60); Start-Sleep 1; $b=Icon $n; "icon $n at $b"; Shot "tray-1"; if(-not $b){ $failed=$true; continue }
  [W]::Start([uint32]$p.Id); [W]::Click($b[0],$b[1],60); Start-Sleep 2; $ok=Up; Shot "tray-2-$i"; $log=[W]::Stop(); Check "tray $n : panel stays open" $ok; $log
  [W]::Start([uint32]$p.Id); [W]::Click(140,450,60); Start-Sleep 1; $now=Up; $log=[W]::Stop(); Check "tray $n : click outside then closes" ($ok -and -not $now); $log
}}}
if($suite -eq 'cold'){ foreach($f in 'clock','sound'){ foreach($k in 'volume','speed'){ foreach($d in 100,500,1000,1300){
  Esc; App; Get-Process ShellExperienceHost,ShellHost -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 1500; App; $b=Btn $k
  [W]::Start([uint32]$p.Id); [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep -Milliseconds $d; [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds 3500; $ok=Up; Shot "cold-$f-$k-$d"; $log=[W]::Stop()
  Check "cold $f, wait $d -> $k : panel stays open" $ok; $log
  [W]::Click(140,450,60); Start-Sleep -Milliseconds 800; Check "cold $f, wait $d -> $k : click outside then closes" ($ok -and -not (Up))
}}}}
if($suite -eq 'steal'){ foreach($k in 'volume','display','speed'){ foreach($d in 60,300,700,1600){
  Esc; App; $b=Btn $k; [W]::Start([uint32]$p.Id); [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds $d; [W]::Steal(); Start-Sleep 1; $ok=Up; $log=[W]::Stop()
  if($d -lt 1000){ Check "$k : focus stolen after $d ms, panel stays" $ok } else { Check "$k : focus taken after $d ms, panel closes" (-not $ok) }; $log
  if($d -lt 1000){ [W]::Click(140,450,60); Start-Sleep -Milliseconds 800; Check "$k : click outside then closes" ($ok -and -not (Up)) }
}}}
if($suite -eq 'close'){
foreach($f in 'none','sound'){ foreach($k in 'volume','display','speed'){ foreach($settle in 1500,250){
  App; if($flyouts[$f]){ [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep 1 }
  $b=Btn $k; [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds $settle; $was=Up
  [W]::Start([uint32]$p.Id); [W]::Click(140,450,60); Start-Sleep -Milliseconds 1200; $now=Up; $log=[W]::Stop()
  Check "$f/$k/$settle : click outside closes (was open: $was)" ($was -and -not $now); if(-not $was -or $now){ $log }
  App; if($flyouts[$f]){ [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep 1 }
  [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds $settle; $was=Up
  [W]::Start([uint32]$p.Id); [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds 1500; $now=Up; $log=[W]::Stop()
  Check "$f/$k/$settle : same button closes (was open: $was)" ($was -and -not $now); if(-not $was -or $now){ $log }
}}}
foreach($k in 'volume','display'){ $o=@{volume='display';display='speed'}[$k]
  App; $b=Btn $k; [W]::Click($b[0],$b[1],60); Start-Sleep 1; $b=Btn $o; [W]::Start([uint32]$p.Id); [W]::Click($b[0],$b[1],60); Start-Sleep 2; $now=Up; $log=[W]::Stop(); Check "$k -> $o : switches" $now; $log }
App; $b=Btn 'volume'; [W]::Click($b[0],$b[1],60); Start-Sleep 1; Esc; Check 'Esc closes' (-not (Up))
App; $b=Btn 'volume'; [W]::Click($b[0],$b[1],60); Start-Sleep 1; [W]::Start([uint32]$p.Id); [W]::Click(894,744,60); Start-Sleep 2; $now=Up; $log=[W]::Stop(); Shot 'panel-then-sound'; Check 'opening the Windows sound menu closes the panel' (-not $now); $log
App; $b=Btn 'volume'; [W]::Click($b[0],$b[1],60); Start-Sleep 1; [System.Windows.Forms.SendKeys]::SendWait('%{TAB}'); Start-Sleep 1; Check 'Alt+Tab closes' (-not (Up))
}
Check 'app still running' (-not $p.HasExited)
Stop-Process -Id $p.Id -Force
if($failed){ 'RESULT: FAIL' } else { 'RESULT: PASS' }
