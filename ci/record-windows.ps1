# Recording on a real Windows the way people do it: with the bar, the mouse and the keyboard.
. "$PSScriptRoot\hands.ps1"
function Show-File($f, $name) { $b = [IO.File]::ReadAllBytes($f); "FILE $name $($b.Length)"; $t = [Convert]::ToBase64String($b); for ($i = 0; $i -lt $t.Length; $i += 4000) { "PIC $name " + $t.Substring($i, [Math]::Min(4000, $t.Length - $i)) } }
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null
Set-Content $conf @('guided = yes', 'seen_help = yes', 'language = zh', "folder = $PWD\films", 'film = 30 3 0 -psck')
$c = Start-Process cmd '/c "mode con cols=80 lines=25 & for /l %i in (1,1,1000000) do @echo %i %random%"' -PassThru; Wait-Ms 2500
Add-Type 'using System; using System.Runtime.InteropServices; public static class V { [DllImport("user32.dll")] public static extern IntPtr FindWindow(string c, string n); [StructLayout(LayoutKind.Sequential)] public struct CI { public int size, flags; public IntPtr cursor; public int x, y; } [DllImport("user32.dll")] public static extern bool GetCursorInfo(ref CI i); }'
[U]::MoveWindow([U]::GetForegroundWindow(), 60, 60, 700, 450, $true) | Out-Null; Wait-Ms 500
$env:JIE_TONE = 1; $env:JIE_SEEN = 1
$p = Jie; Wait-Ms 1500; "MEMORY waiting $([int]($p.PrivateMemorySize64 / 1KB)) KB"
"== the bar, the camera"
Tell 'record'; Wait-Ms 900; Drag 100 100 900 560; Wait-Ms 700; Click 470 595; Click 432 595; Wait-Ms 2500; Look 'ready'
Drag 190 470 760 250; Drag 330 595 430 660; Click 804 660; Wait-Ms 1200; Look 'count'; Click 500 330; Wait-Ms 1500; Click 819 744; Wait-Ms 700; Look 'tray'; Click 819 744; Wait-Ms 300
"== clicks, keys, drawing"
[U]::keybd_event(0x11,0,0,0); [U]::keybd_event(0x10,0,0,0); Tap 0x4B; [U]::keybd_event(0x10,0,2,0); [U]::keybd_event(0x11,0,2,0)
Move-To 290 290; Move-To 300 300; [U]::mouse_event(2,0,0,0,0); Wait-Ms 250; $i = New-Object 'V+CI'; $i.size = [Runtime.InteropServices.Marshal]::SizeOf($i); [V]::GetCursorInfo([ref]$i) | Out-Null; "pointer shown: $($i.flags) at $($i.x) $($i.y)"; Look 'click'; [U]::mouse_event(4,0,0,0,0); Wait-Ms 300
Click 578 660; Wait-Ms 400; Drag 200 200 520 420; Wait-Ms 300; Look 'draw'; $p.Refresh(); "MEMORY recording $([int]($p.PrivateMemorySize64 / 1KB)) KB"
"== the cutting window"
Tell 'record'; Wait-Ms 4000; Look 'cutter'; Tap 0x20; Wait-Ms 1200; Look 'playing'; Tap 0x20
Get-Content err.txt | Where-Object { $_ -notmatch 'Input|ms$|Timer|Wake' } | Select-Object -Last 15
"== made into a GIF"
Click 207 628; Wait-Ms 300; Look 'gif'; Tap 0x1B; Wait-Ms 600; Tell 'history'; Wait-Ms 1500; Look 'history'; Tap 0x1B; Wait-Ms 400
$p.Refresh(); "MEMORY after $([int]($p.PrivateMemorySize64 / 1KB)) KB"
$f = Get-ChildItem -Recurse "$PWD\films", "$env:USERPROFILE\Videos" -Include *.mp4 -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
if ($f) { Show-File $f.FullName 'film.mp4' } else { 'no film' }
Tell 'quit'; Stop-Process $c -ErrorAction SilentlyContinue
