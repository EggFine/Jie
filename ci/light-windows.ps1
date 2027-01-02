# Files that are brighter than white. The machine has no such screen, so a darker white is
# taken for one that is: everything above a quarter of the light shines then.
. "$PSScriptRoot\hands.ps1"
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null
"guided = yes`nseen_help = yes`nlanguage = zh`nthumb = 0`nbright = yes`n" | Set-Content -NoNewline $conf
function Shot-To($f, $white) {
  if ($white) { $env:JIE_LAMP = $white }
  $t = [Diagnostics.Stopwatch]::StartNew()
  $q = Start-Process $exe "screen -o $PWD\$f" -PassThru -RedirectStandardError "$PWD\e.txt"
  if (!$q.WaitForExit(15000)) { "$f never came"; Stop-Process $q }
  $env:JIE_LAMP = $null
  if (Test-Path $f) { "LIGHT $f white $white $((Get-Item $f).Length) bytes, $($t.ElapsedMilliseconds) ms" } else { "LIGHT $f is missing" }
  Get-Content e.txt | Select-String 'lamps|film|jie:|panic'
}
# Something white, and something that moves.
$w = New-Object Windows.Forms.Form; $w.FormBorderStyle = 'None'; $w.StartPosition = 'Manual'; $w.BackColor = 'White'; $w.TopMost = $true; $w.SetBounds(200, 200, 300, 200); $w.Show(); $w.Refresh(); [Windows.Forms.Application]::DoEvents(); Wait-Ms 500
Shot-To plain.png; Shot-To one.png 1; Shot-To plain.jpg; Shot-To lamp.jpg 0.25; Shot-To lamp.png 0.25
function Same($a, $b) {
  $x = New-Object Drawing.Bitmap "$PWD\$a"; $y = New-Object Drawing.Bitmap "$PWD\$b"; $most = 0; $n = 0
  for ($j = 0; $j -lt $x.Height; $j += 7) { for ($i = 0; $i -lt $x.Width; $i += 7) {
    $p = $x.GetPixel($i, $j); $q = $y.GetPixel($i, $j)
    $d = [Math]::Max([Math]::Abs($p.R - $q.R), [Math]::Max([Math]::Abs($p.G - $q.G), [Math]::Abs($p.B - $q.B)))
    if ($d -gt 2) { $n++ }; if ($d -gt $most) { $most = $d } } }
  "LIGHT $a and $b : $($x.Width) x $($x.Height), $n places differ, at most by $most"
  $x.Dispose(); $y.Dispose()
}
if (Test-Path one.png) { Same plain.png one.png }
if (Test-Path lamp.jpg) {
  $d = [IO.File]::ReadAllBytes("$PWD\lamp.jpg"); $s = [Text.Encoding]::GetEncoding(28591).GetString($d)
  $m = $s.IndexOf("MPF`0") + 4
  if ($m -gt 4) {
    $first = [BitConverter]::ToInt32($d, $m + 54); $size = [BitConverter]::ToInt32($d, $m + 70)
    "LIGHT picture $first bytes, light $size bytes, file $($d.Length)"
    [IO.File]::WriteAllBytes("$PWD\glow.jpg", $d[$first..($d.Length - 1)])
    $g = New-Object Drawing.Bitmap "$PWD\glow.jpg"; $b = New-Object Drawing.Bitmap "$PWD\plain.png"; $l = New-Object Drawing.Bitmap "$PWD\lamp.jpg"
    foreach ($p in @(@(300, 300), @(20, 400), @(600, 740), @(900, 100))) { "LIGHT at $p plain $($b.GetPixel($p[0], $p[1]).Name) picture $($l.GetPixel($p[0], $p[1]).Name) light $($g.GetPixel($p[0], $p[1]).Name)" }
    Show-Picture $g glow; Show-Picture $l lamp; Show-Picture $b plain
  } else { "LIGHT no second picture in lamp.jpg" }
}
# A recording and a long screenshot, as on such a screen.
$env:JIE_LAMP = 1
$q = New-Object Diagnostics.ProcessStartInfo $exe, '--apart zh take "150 150 400 300" 30 -p lamp.mp4'
$q.WorkingDirectory = "$PWD"; $q.UseShellExecute = $false; $q.RedirectStandardInput = $true; $q.RedirectStandardError = $true
$q = [Diagnostics.Process]::Start($q); foreach ($i in 1..15) { $w.Left += 4; [Windows.Forms.Application]::DoEvents(); Wait-Ms 100 }; $q.StandardInput.WriteLine(""); $q.StandardInput.WriteLine("stop"); if (!$q.WaitForExit(8000)) { "LIGHT it does not stop"; $q.Kill() }
"LIGHT " + ($q.StandardError.ReadToEnd() -replace "`r?`n", ' / ')
$t = [Convert]::ToBase64String([IO.File]::ReadAllBytes("$PWD\lamp.mp4")); for ($i = 0; $i -lt $t.Length; $i += 4000) { "MP4 " + $t.Substring($i, [Math]::Min(4000, $t.Length - $i)) }
$p = Jie; Wait-Ms 1200; Tell scroll; Wait-Ms 900; Drag 150 150 650 450; Wait-Ms 1200; "LIGHT while it scrolls: $(@(Get-Process jie).Count) of us"; Look scrolls; Click 827 549; Wait-Ms 1000; Look board; Tap 0x0D; Wait-Ms 800
$c = [Windows.Forms.Clipboard]::GetImage(); if ($c) { "LIGHT long picture $($c.Width) x $($c.Height)"; Show-Picture $c long } else { "LIGHT nothing was copied" }
Wait-Ms 2500; "LIGHT afterwards: $(@(Get-Process jie).Count) of us"; Tell quit; Get-Content err.txt | Select-String 'jie:|panic'; $env:JIE_LAMP = $null
Remove-Item $conf
