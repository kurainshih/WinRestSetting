param([string]$suite,[string]$bin,[string]$out)
$ErrorActionPreference='Continue'
New-Item -ItemType Directory -Force $out | Out-Null
Add-Type -AssemblyName System.Drawing,System.Windows.Forms
Add-Type @"
using System;using System.Text;using System.Collections.Generic;using System.Runtime.InteropServices;
public class W{
 public delegate bool P(IntPtr h,IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(P p,IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w,P p,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string c,string t);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out R r);
 [DllImport("user32.dll")] static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] static extern void mouse_event(uint f,uint x,uint y,uint d,UIntPtr e);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public struct R{public int l,t,r,b;}
 static P Add(List<string> o,uint pid){return (h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);var s=new StringBuilder(300);GetWindowText(h,s,300);o.Add(r.l+"|"+r.t+"|"+(r.r-r.l)+"|"+(r.b-r.t)+"|"+s);}return true;};}
 public static List<string> Top(uint pid){var o=new List<string>();EnumWindows(Add(o,pid),IntPtr.Zero);return o;}
 public static List<string> Bar(uint pid){var o=new List<string>();EnumChildWindows(FindWindow("Shell_TrayWnd",null),Add(o,pid),IntPtr.Zero);return o;}
 public static void Move(int x,int y){SetCursorPos(x,y);}
 public static void Click(int x,int y,bool right){SetCursorPos(x,y);System.Threading.Thread.Sleep(250);mouse_event(right?8u:2u,0,0,0,UIntPtr.Zero);System.Threading.Thread.Sleep(60);mouse_event(right?16u:4u,0,0,0,UIntPtr.Zero);}
}
"@
[W]::SetProcessDPIAware() | Out-Null
Set-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize AppsUseLightTheme 0 -Type DWord
$srv="$pwd\srv"; $hosts="$env:SystemRoot\System32\drivers\etc\hosts"
$run='HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'; $state="$env:APPDATA\WinRestSetting"
if(-not (Test-Path $run)){ New-Item $run -Force | Out-Null }
function Grab(){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $g.Dispose(); $i }
function Shot($n){ $i=Grab; $i.Save("$out\$n.png"); $i.Dispose() }
function Mode($m){ [IO.File]::WriteAllText("$srv\mode.txt",$m) }
function Check($what,$ok){ if($ok){"PASS $what"}else{"FAIL $what"; $script:failed=$true} }
function Until($sec,[scriptblock]$c){ $t=Get-Date; while(((Get-Date)-$t).TotalSeconds -lt $sec){ if(& $c){return $true}; Start-Sleep -Milliseconds 200 }; $false }
function Sha($f){ (Get-FileHash $f -Algorithm SHA256).Hash }
# 主程式（不算看圖視窗）
function Mains(){ @(Get-CimInstance Win32_Process | ? { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($script:dir,'OrdinalIgnoreCase') -and $_.CommandLine -notlike '*--view*' }) }
function StopAll(){ Get-CimInstance Win32_Process | ? { $_.ExecutablePath -like 'C:\wrs test\*' } | % { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }; Start-Sleep 1 }
function Setup($name,$src='old.exe'){ StopAll; Remove-Item 'C:\wrs test',$state -Recurse -Force -ErrorAction SilentlyContinue; $script:dir='C:\wrs test\軟體'; New-Item -ItemType Directory -Force $script:dir | Out-Null; $script:exe="$script:dir\$name"; Copy-Item "$bin\$src" $script:exe; $script:before=Sha $script:exe }
function Launch(){ $script:p=Start-Process $script:exe -PassThru; [void](Until 15 { [W]::Bar([uint32]$script:p.Id).Count -gt 0 }); Start-Sleep 2 }
# 右鍵選單 → 關於（倒數第二項）
function About(){ $r=[W]::Bar([uint32]$script:p.Id)[0].Split('|') | % { $_ }; $x=[int]$r[0];$y=[int]$r[1];$w=[int]$r[2];$h=[int]$r[3]
  [W]::Click($x+$w-12,$y+[int]($h/2),$true); Start-Sleep 1; [System.Windows.Forms.SendKeys]::SendWait('{UP}'); Start-Sleep -Milliseconds 200; [System.Windows.Forms.SendKeys]::SendWait('{UP}'); Start-Sleep -Milliseconds 300
  if($script:menuShot){ Shot $script:menuShot; $script:menuShot=$null }
  [System.Windows.Forms.SendKeys]::SendWait('{ENTER}'); [void](Until 10 { [W]::Top([uint32]$script:p.Id) | ? { $_ -like '*|WinRestSetting' } }) }
# 找畫面上強調色（#4cc2ff）的大按鈕
function Accent(){ $i=Grab; $hit=$null; for($y=60;$y -lt $i.Height-60 -and -not $hit;$y+=6){ $n=0; for($x=$i.Width-1;$x -gt 500;$x-=4){ $c=$i.GetPixel($x,$y); if([Math]::Abs($c.R-0x4c) -lt 6 -and [Math]::Abs($c.G-0xc2) -lt 6 -and $c.B -gt 0xf8){$n++; $last=$x} }; if($n -ge 14 -and $n -le 40){ $hit=@(($last+$n*2),($y+14)) } }; $i.Dispose(); $hit }
function ClickUpdate(){ $script:btn=$null; [W]::Move(600,20); Start-Sleep -Milliseconds 400; [void](Until 15 { $script:btn=Accent; $script:btn }); if($script:btn){ if($args[0]){ Shot $args[0] }; [W]::Click($script:btn[0],$script:btn[1],$false) }; [bool]$script:btn }
function Still($label){ Check "$label：原本的程式還在執行" (-not $script:p.HasExited); Check "$label：exe 沒有變" ((Test-Path $script:exe) -and (Sha $script:exe) -eq $script:before); $f=@(Get-ChildItem $script:dir -Force | % Name); Check "$label：沒有多出檔案（$($f -join ', ')）" ($f.Count -eq 1); Check "$label：沒有留下更新紀錄" (-not (Test-Path "$state\update.json")) }
function FakeGitHub(){
  New-Item -ItemType Directory -Force $srv | Out-Null; Copy-Item "$bin\new.exe" "$srv\new.exe"; Mode 'ok'
  & 'C:\Program Files\Git\usr\bin\openssl.exe' req -x509 -newkey rsa:2048 -nodes -days 2 -keyout "$srv\key.pem" -out "$srv\cert.pem" -subj '/CN=github.com' -addext 'subjectAltName=DNS:github.com,DNS:api.github.com' 2>$null
  Import-Certificate "$srv\cert.pem" -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
  $script:oldHosts=[IO.File]::ReadAllText($hosts); [IO.File]::AppendAllText($hosts,"`r`n127.0.0.1 api.github.com`r`n127.0.0.1 github.com`r`n"); ipconfig /flushdns | Out-Null
  $script:server=Start-Process python -ArgumentList @('tmp/server.py',"`"$srv`"") -PassThru -RedirectStandardError "$out\server.err"; Start-Sleep 2
}
"display $([System.Windows.Forms.Screen]::PrimaryScreen.Bounds)  $((Get-CimInstance Win32_OperatingSystem).Caption)"
try {
if($suite -eq 'flow'){
  FakeGitHub
  '--- 檔名有版本號、開機啟動開著、看圖視窗開著'
  Setup 'WinRestSetting-v0.18.0-windows-x64.exe'; Mode 'slow'; $newSha=Sha "$bin\new.exe"
  Set-ItemProperty $run WinRestSetting "`"$exe`""
  $view=Start-Process $exe -ArgumentList '--view' -PassThru; Start-Sleep 3; Launch
  $r=[W]::Bar([uint32]$p.Id)[0].Split('|'); $n=0
  foreach($dx in 20,([int]$r[2]-40),([int]$r[2]-12)){ $n++; [W]::Click([int]$r[0]+$dx,[int]$r[1]+[int]([int]$r[3]/2),$true); Start-Sleep 1; Shot "f0$n-menu"; [System.Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep -Milliseconds 500 }
  $menuShot='f04-menu-about'; About
  Check '找到新版並顯示「立即更新」' (ClickUpdate 'f05-available'); Start-Sleep 3; Shot 'f06-downloading'
  Check '舊版自己結束' (Until 40 { $p.HasExited })
  Check '新版以 WinRestSetting.exe 啟動' (Until 20 { (Mains).ExecutablePath -eq "$dir\WinRestSetting.exe" }); Start-Sleep 5; Shot 'f07-updated'
  Check '只有一個主程式' ((Mains).Count -eq 1)
  Check '新版內容正確' ((Sha "$dir\WinRestSetting.exe") -eq $newSha)
  Check "開機啟動指到新檔：$((Get-ItemProperty $run).WinRestSetting)" ((Get-ItemProperty $run).WinRestSetting -eq "`"$dir\WinRestSetting.exe`"")
  Start-Sleep 12; Check '看圖視窗沒有被關掉，舊檔還在' ((-not $view.HasExited) -and (Test-Path $exe))
  Stop-Process -Id $view.Id -Force
  Check '看圖視窗關掉後舊檔自動刪除' (Until 15 { -not (Test-Path $exe) }); Check '更新紀錄清掉了' (Until 5 { -not (Test-Path "$state\update.json") })
  "files: $((Get-ChildItem $dir | % Name) -join ', ')"
  Get-CimInstance Win32_Process | ? { $_.ExecutablePath -like 'C:\wrs test\*' } | % { "proc $($_.CommandLine)" }
  '--- 檔名固定，取消下載之後再更新一次'
  Setup 'WinRestSetting.exe'; Mode 'cancel'; Set-ItemProperty $run WinRestSetting "`"$exe`""; Launch; About
  [void](ClickUpdate); Start-Sleep 2; [W]::Click($btn[0],$btn[1],$false); Start-Sleep 2; Shot 'f08-cancelled'; Still '取消下載'
  Mode 'ok'; Check '取消後可以再按「立即更新」' (ClickUpdate)
  Check '舊版自己結束' (Until 40 { $p.HasExited }); Start-Sleep 4; Shot 'f09-updated-same-name'
  Check '新版在同一個檔名' ((Sha $exe) -eq $newSha -and (Mains).Count -eq 1 -and (Mains).ExecutablePath -eq $exe)
  Check '舊檔先留著' (Test-Path "$dir\WinRestSetting.old.exe")
  Check '十幾秒後自動刪除' (Until 20 { @(Get-ChildItem $dir).Count -eq 1 }); Check '開機啟動沒有變' ((Get-ItemProperty $run).WinRestSetting -eq "`"$exe`"")
  '--- 更新後再正常啟動一次'
  StopAll; $script:p=Start-Process $exe -PassThru; Start-Sleep 5; Check '正常啟動不會再跳「關於」視窗' (-not ([W]::Top([uint32]$p.Id) | ? { $_ -like '*|WinRestSetting' }))
}
if($suite -eq 'failures'){
  FakeGitHub
  foreach($c in @(@('corrupt','內容被改過'),@('truncate','下載到一半斷線'),@('garbage','檔案不是程式'),@('wrongversion','版本號不符'))){
    "--- $($c[1])"; Setup 'WinRestSetting-v0.18.0-windows-x64.exe'; Mode $c[0]; Launch; About; Check "$($c[1])：按得到更新" (ClickUpdate); Start-Sleep 7; Shot "x-$($c[0])"; Still $c[1] }
  '--- exe 被別的程式鎖住（換檔失敗）'
  Setup 'WinRestSetting.exe'; Mode 'ok'; Launch; About; $lock=[IO.File]::Open($exe,'Open','Read','Read'); [void](ClickUpdate); Start-Sleep 9; Shot 'x-locked'; $lock.Close(); Still '鎖住'
  '--- 資料夾不能寫入'
  Setup 'WinRestSetting.exe'; icacls $dir /deny "${env:USERNAME}:(WD,AD)" | Out-Null; Launch; About; [void](ClickUpdate); Start-Sleep 3; Shot 'x-readonly'; Still '不能寫入'; icacls $dir /remove:d $env:USERNAME | Out-Null
  '--- 下載到一半被強制結束，再重新打開'
  Setup 'WinRestSetting.exe'; Mode 'slow'; Launch; About; [void](ClickUpdate); Start-Sleep 3; Stop-Process -Id $p.Id -Force; Start-Sleep 1; "after kill: $((Get-ChildItem $dir | % Name) -join ', ')"; Launch; Still '強制結束後重開'
  '--- 查詢次數用完'
  Setup 'WinRestSetting.exe'; Mode 'ratelimit'; Launch; About; Start-Sleep 3; Shot 'x-ratelimit'; Still '次數用完'
  '--- 沒有網路'
  Stop-Process -Id $server.Id -Force; Setup 'WinRestSetting.exe'; Launch; About; Start-Sleep 6; Shot 'x-offline'; Still '沒有網路'
}
if($suite -eq 'monitor'){
  $zip='WinDivert-2.2.2-A.zip'; Invoke-WebRequest "https://github.com/basil00/WinDivert/releases/download/v2.2.2/$zip" -OutFile $zip
  FakeGitHub; Mode 'ok'; Setup 'WinRestSetting.exe'
  New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\WinRestSetting" | Out-Null; Copy-Item $zip "$env:LOCALAPPDATA\WinRestSetting\"
  Launch; About; [W]::Click(98,198,$false); Start-Sleep 2; Shot 'm1-network'; [W]::Click(909,331,$false)
  Check '流量監看的 helper 啟動了' (Until 15 { (Get-CimInstance Win32_Process | ? { $_.CommandLine -like '*--netctl*' -and $_.ExecutablePath -eq $exe }) }); Start-Sleep 3; Shot 'm2-monitoring'
  [W]::Click(98,440,$false); Start-Sleep 2; Check '監看中按得到更新' (ClickUpdate 'm3-available')
  Check '舊版自己結束' (Until 40 { $p.HasExited }); Check '舊的 helper 也結束' (Until 10 { -not (Get-CimInstance Win32_Process | ? { $_.CommandLine -like '*--netctl*' }) }); Start-Sleep 4; Shot 'm4-updated'
  Check '新版啟動' ((Mains).Count -eq 1 -and (Sha $exe) -eq (Sha "$bin\new.exe")); Check '舊檔刪除' (Until 25 { @(Get-ChildItem $dir).Count -eq 1 })
}
if($suite -eq 'released'){
  '--- 真的 GitHub：公開發布的 v0.18.0 更新到公開發布的 v0.18.1'
  $latest=$null; [void](Until 1200 { $script:latest=try{ Invoke-RestMethod 'https://api.github.com/repos/kurainshih/WinRestSetting/releases/latest' -Headers @{Authorization="Bearer $env:GH_TOKEN"} }catch{$null}; if($script:latest.tag_name -eq 'v0.18.1' -and $script:latest.assets.Count){$true}else{Start-Sleep 15; $false} })
  "latest $($latest.tag_name) $($latest.assets[0].name) $($latest.assets[0].size) $($latest.assets[0].digest)"
  "starting exe sha256 $(Sha "$bin\old.exe")"
  Setup 'WinRestSetting-v0.18.0-windows-x64.exe'; Set-ItemProperty $run WinRestSetting "`"$exe`""; Launch; About
  Check '找到 v0.18.1' (ClickUpdate 'p1-available'); Check '舊版自己結束' (Until 90 { $p.HasExited })
  Check '正式版以 WinRestSetting.exe 啟動' (Until 20 { (Mains).ExecutablePath -eq "$dir\WinRestSetting.exe" }); Start-Sleep 5; Shot 'p2-updated'
  Check '內容跟 GitHub 的檢查碼一樣' ("sha256:$((Sha "$dir\WinRestSetting.exe").ToLower())" -eq $latest.assets[0].digest)
  Check '開機啟動指到新檔' ((Get-ItemProperty $run).WinRestSetting -eq "`"$dir\WinRestSetting.exe`"")
  Check '舊檔自動刪除' (Until 25 { @(Get-ChildItem $dir).Count -eq 1 }); Check '更新紀錄清掉了' (Until 5 { -not (Test-Path "$state\update.json") })
  StopAll; $exe="$dir\WinRestSetting.exe"; $before=Sha $exe; Launch; About; Start-Sleep 4; Shot 'p3-released-about'; Still '正式版重新打開'
}
if($suite -eq 'real'){
  '--- 真的 GitHub：0.18.0 應該是最新版'
  Setup 'WinRestSetting.exe'; Launch; About; Start-Sleep 5; Shot 'r1-up-to-date'; Still '已是最新'
  '--- 真的 GitHub：0.16.9 找到並下載 v0.17.0（v0.17.0 沒有試跑功能，應該停在試跑這步）'
  Setup 'WinRestSetting.exe' 'older.exe'; Launch; About; Check '找到真的 v0.17.0' (ClickUpdate 'r2-real-available')
  Start-Sleep 15; Shot 'r3-self-check'; Get-CimInstance Win32_Process | ? { $_.ExecutablePath -like 'C:\wrs test\*' } | % { "proc $($_.CommandLine)" }
  if(Test-Path "$dir\WinRestSetting.update.exe"){ "downloaded sha256 $(Sha "$dir\WinRestSetting.update.exe")" }
  Start-Sleep 58; Shot 'r4-after-timeout'; Still '試跑沒有回應'
}
} finally {
  if($oldHosts){ [IO.File]::WriteAllText($hosts,$oldHosts); ipconfig /flushdns | Out-Null }
  if($server){ Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
  if(Test-Path "$srv\server.log"){ '--- server.log'; Get-Content "$srv\server.log" }
  StopAll
}
if($failed){ 'RESULT: FAIL' } else { 'RESULT: PASS' }
