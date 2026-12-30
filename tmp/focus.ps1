param([string]$exe,[string]$out)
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
 static Stopwatch sw=new Stopwatch();static List<string> log=new List<string>();static volatile bool on;static Thread t;
 public static void Mark(string s){lock(log)log.Add("      "+sw.ElapsedMilliseconds.ToString().PadLeft(6)+" ms  "+s);}
 public static void Start(uint pid){log.Clear();sw.Restart();on=true;t=new Thread(()=>{string lf=null,lp=null;while(on){IntPtr f=GetForegroundWindow();uint p;GetWindowThreadProcessId(f,out p);string n="-";try{n=Process.GetProcessById((int)p).ProcessName;}catch{}string a="foreground "+n+" "+Cls(f)+" "+f;if(a!=lf){Mark(a);lf=a;}string b=Panel(pid);if(b!=lp){Mark("panel "+(b==""?"none":b));lp=b;}Thread.Sleep(2);}});t.Start();}
 public static string Stop(){on=false;t.Join();return String.Join("\n",log);}
 public static void Click(int x,int y,int hold){SetCursorPos(x,y);Thread.Sleep(200);Mark("mouse down "+x+","+y);mouse_event(2u,0,0,0,UIntPtr.Zero);Thread.Sleep(hold);mouse_event(4u,0,0,0,UIntPtr.Zero);Mark("mouse up");}
}
"@
[W]::SetProcessDPIAware() | Out-Null
function Shot($n){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $g.Dispose(); $i.Save("$out\$n.png"); $i.Dispose() }
function Check($what,$ok){ if($ok){"PASS $what"}else{"FAIL $what"; $script:failed=$true} }
function Up(){ [W]::Panel([uint32]$p.Id) -ne '' }
function Esc(){ [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 700 }
function App(){ [W]::Click(300,250,60); Start-Sleep -Milliseconds 700 }   # 點記事本：關掉所有跳窗，前景是一般程式
function Btn($k){ $r=[W]::Bar([uint32]$p.Id)[0].Split('|'); $dx=@{speed=20;volume=[int]$r[2]-40;display=[int]$r[2]-12}[$k]; @(([int]$r[0]+$dx),([int]$r[1]+[int]([int]$r[3]/2))) }
"display $([System.Windows.Forms.Screen]::PrimaryScreen.Bounds)  $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)"
(New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 1
Start-Process notepad; Start-Sleep 4
$p=Start-Process $exe -PassThru; $t=0; while([W]::Bar([uint32]$p.Id).Count -eq 0 -and $t++ -lt 60){ Start-Sleep -Milliseconds 250 }; Start-Sleep 4
"bar $([W]::Bar([uint32]$p.Id))"
Shot '00-start'
$flyouts=[ordered]@{ none=$null; sound=@(894,744); clock=@(950,744); start=@(265,744); overflow=@(805,744) }
foreach($f in $flyouts.Keys){ foreach($k in 'volume','display','speed'){ foreach($wait in 1500,150){
  if($f -eq 'none' -and $wait -eq 150){ continue }
  App
  [W]::Start([uint32]$p.Id)
  if($flyouts[$f]){ [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep -Milliseconds $wait; if($k -eq 'volume' -and $wait -gt 1000){ Shot "$f-1-windows" } }
  $b=Btn $k; [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds 2500
  $ok=Up; if($wait -gt 1000){ Shot "$f-2-$k" }; $log=[W]::Stop()
  Check "$f($wait) -> $k : panel stays open" $ok; $log
}}}
'--- closing'
foreach($f in 'none','sound'){ foreach($k in 'volume','display','speed'){ foreach($settle in 1500,250){
  App; if($flyouts[$f]){ [W]::Click($flyouts[$f][0],$flyouts[$f][1],60); Start-Sleep 1 }
  $b=Btn $k; [W]::Click($b[0],$b[1],60); Start-Sleep -Milliseconds $settle; $was=Up
  [W]::Start([uint32]$p.Id); [W]::Click(300,250,60); Start-Sleep -Milliseconds 1200; $now=Up; $log=[W]::Stop()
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
Check 'app still running' (-not $p.HasExited)
Stop-Process -Id $p.Id -Force
if($failed){ 'RESULT: FAIL' } else { 'RESULT: PASS' }
