# Recording on a real Windows; the films go into the log and are looked at elsewhere.
. "$PSScriptRoot\hands.ps1"
function Show-File($f) { $b = [IO.File]::ReadAllBytes("$PWD\$f"); "FILE $f $($b.Length)"; $t = [Convert]::ToBase64String($b); for ($i = 0; $i -lt $t.Length; $i += 4000) { "PIC $f " + $t.Substring($i, [Math]::Min(4000, $t.Length - $i)) } }
# Start recording; orders are [wait, words] in turns.
function Take($area, $fps, $flags, $file, $last, $orders, [scriptblock]$between) {
  $i = New-Object Diagnostics.ProcessStartInfo $exe, "--apart zh take `"$area`" $fps $flags $file $last"
  $i.UseShellExecute = $false; $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.RedirectStandardError = $true; $i.WorkingDirectory = "$PWD"
  $p = [Diagnostics.Process]::Start($i); $o = $p.StandardOutput.ReadToEndAsync(); $e = $p.StandardError.ReadToEndAsync()
  $t = Get-Date; if ($between) { Wait-Ms 800; & $between $p; "between took $([int]((Get-Date) - $t).TotalMilliseconds) ms" }
  $p.StandardInput.WriteLine('') # PowerShell puts a byte order mark before its first words
  for ($k = 0; $k -lt $orders.Count; $k += 2) { Wait-Ms $orders[$k]; $p.StandardInput.WriteLine($orders[$k + 1]) }
  if (!$p.WaitForExit(15000)) { 'did not end'; $p.Kill() }
  $l = $o.Result -split "`r?`n" | Where-Object { $_ }; $l | Where-Object { $_ -notmatch '^at ' }; $l | Where-Object { $_ -match '^at ' } | Select-Object -Last 1; $e.Result -split "`r?`n" | Select-Object -First 6
}
$c = Start-Process cmd '/c "mode con cols=80 lines=25 & for /l %i in (1,1,1000000) do @echo %i %random%"' -PassThru; Wait-Ms 2500
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class V { [DllImport("user32.dll")] public static extern IntPtr FindWindow(string c, string n); [DllImport("user32.dll")] public static extern bool SetWindowDisplayAffinity(IntPtr h, uint a); }
'@
$w = [U]::GetForegroundWindow(); [U]::MoveWindow($w, 60, 60, 700, 450, $true) | Out-Null; Wait-Ms 500; Look 'before'
"== the picture, and beeps"
$env:JIE_TONE = 1; Take '60 60 640 360' 30 '-p' 'one.mp4' '' @(3000, 'stop') { Move-To 200 200; Wait-Ms 300; Move-To 300 250; Wait-Ms 300; Move-To 420 300 }; $env:JIE_TONE = $null; Show-File 'one.mp4'
"== sound, to be looked at elsewhere"
if (Test-Path beep.m4a) { Show-File 'beep.m4a' }
"== what it can become"
(& $exe --apart zh outs | Out-String).Trim()
function Make($to, $choice) {
  $i = New-Object Diagnostics.ProcessStartInfo $exe, "--apart zh make one.mp4 $to `"$choice`" `"back 12 50 40 auto 0`" 1 4282409089 `"`""
  $i.UseShellExecute = $false; $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.WorkingDirectory = "$PWD"; $t = Get-Date
  $p = [Diagnostics.Process]::Start($i); $o = $p.StandardOutput.ReadToEndAsync(); if (!$p.WaitForExit(40000)) { 'did not end'; $p.Kill() }
  "$to $([int]((Get-Date) - $t).TotalMilliseconds) ms $((Get-Item $to -ErrorAction SilentlyContinue).Length) bytes " + (($o.Result -split "`r?`n" | Where-Object { $_ -and $_ -notmatch '^at ' }) -join ' ')
}
Make 'trim.mp4' 'mp4 700 2500 0 0 0 0 100 100 100 100 0 0'; Show-File 'trim.mp4'; Make 'back.mp4' 'mp4 0 2500 0 0 0 0 200 100 30 100 0 2'; Show-File 'back.mp4'; Make 'small.gif' 'gif 0 2000 0 0 0 0 100 100 100 50 0 0'; Make 'clear.mov' 'mov 0 1000 0 0 0 0 100 100 100 100 0 1'; Make 'sound.m4a' 'm4a 0 2500 0 0 0 0 100 100 100 100 0 0'; Make 'clear.webp' 'webp 0 1000 0 0 0 0 100 100 100 100 0 1'
"== a pause, sixty a second"
Take '60 60 640 360' 60 '-p' 'two.mp4' '' @(2000, 'pause', 1000, 'go', 1000, 'stop'); Show-File 'two.mp4'
"== the newer codec"
Take '60 60 640 360' 30 '-ph' 'three.mp4' '' @(2000, 'stop')
"== what the computer plays, the microphone"
Take '60 60 640 360' 30 '-ps' 'four.mp4' '' @(2000, 'stop'); Take '0 0 0 0' 30 '-m' 'five.m4a' '' @(2000, 'stop')
"== the camera"
(ping -n 5 127.0.0.1 | & $exe --apart zh lens 200 0 1 1 | Out-String).Trim()
"== the whole screen, kept for later"
Take '0 0 1024 768' 30 '-p' 'never.mp4' 60 @(5000, 'save 3 six.mp4', 1000, 'drop') { param($p) Wait-Ms 2000; $a = $p.TotalProcessorTime; Wait-Ms 2000; $p.Refresh(); "cpu $([int](($p.TotalProcessorTime - $a).TotalMilliseconds / 20))% memory $([int]($p.PrivateMemorySize64 / 1MB)) MB" }
Get-ChildItem *.mp4 | ForEach-Object { "$($_.Name) $($_.Length)" }; Stop-Process $c -ErrorAction SilentlyContinue
