param([string]$exe,[string]$out)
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
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] static extern void mouse_event(uint f,uint x,uint y,uint d,UIntPtr e);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public struct R{public int l,t,r,b;}
 public static List<string> List(uint pid){var o=new List<string>();EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);o.Add(h+" "+r.l+" "+r.t+" "+(r.r-r.l)+" "+(r.b-r.t));}return true;},IntPtr.Zero);return o;}
 public static void Click(int x,int y){SetCursorPos(x,y);System.Threading.Thread.Sleep(250);mouse_event(2,0,0,0,UIntPtr.Zero);System.Threading.Thread.Sleep(60);mouse_event(4,0,0,0,UIntPtr.Zero);}
 public static void Move(int x,int y){SetCursorPos(x,y);}
 public static void Wheel(int d){mouse_event(0x800,0,0,unchecked((uint)d),UIntPtr.Zero);}
}
"@
[W]::SetProcessDPIAware() | Out-Null
function Shot($n){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $i.Save("$out\$n.png"); $g.Dispose(); $i.Dispose() }
function Wins(){ [W]::List([uint32]$script:p.Id) }
function Panel(){ foreach($w in Wins){ $a=$w.Split(' '); if([int]$a[3] -ge 350 -and [int]$a[3] -le 400){ return @([int]$a[1],[int]$a[2],[int]$a[3],[int]$a[4]) } } }
function Note($n){ "$n windows: $((Wins) -join ' | ')"; Shot $n }
function Run($kind){ $env:WINREST_FLYOUT=$kind; $script:p=Start-Process $exe -PassThru -RedirectStandardError "$out\$kind.log" -RedirectStandardOutput "$out\$kind.out"; Start-Sleep 7 }
function Stop(){ Stop-Process -Id $script:p.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1 }
Run traffic; Note 'traffic-1-list'
$w=Panel
if($w){ $x=$w[0]; $y=$w[1]
 [W]::Click($x+150,$y+190); Start-Sleep 2; Note 'traffic-2-program'
 $w=Panel; [W]::Click($w[0]+24,$w[1]+24); Start-Sleep 2; Note 'traffic-3-back'
 $w=Panel; [W]::Click($w[0]+336,$w[1]+24); Start-Sleep 4; Note 'traffic-4-gear'
 [W]::Click(907,327); Start-Sleep 15; [W]::Click(300,8); Start-Sleep 2; Note 'page-5-started'
 [W]::Click(500,505); Start-Sleep 2; Note 'page-6-program'
 [W]::Click(860,625); Start-Sleep 3; Note 'page-7-limit'
 Get-Content "$env:APPDATA\WinRestSetting\settings.json" | Select-String -Context 0,8 net_rules
 [W]::Click(907,327); Start-Sleep 3; Note 'page-8-stopped'
}
Get-Process win-rest-setting -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Id) $($_.Path)" }
Stop
Run volume; Note 'volume'; $w=Panel; if($w){ [W]::Click($w[0]+150,$w[1]+62); Start-Sleep 2; Note 'volume-2-menu'; [W]::Click($w[0]+150,$w[1]+62) }; Stop
Run display; Note 'display'; Stop
Get-Content "$out\traffic.log" | Select-Object -First 40
