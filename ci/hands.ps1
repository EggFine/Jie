# What the tests on Windows do with the mouse and the keyboard, and how they show pictures.
$exe = "$PWD\target\release\jie.exe"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class U {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int t, bool r);
}
'@
[U]::SetProcessDPIAware() | Out-Null
function Wait-Ms($n) { Start-Sleep -Milliseconds $n }
function Move-To($x, $y) { [U]::SetCursorPos($x, $y) | Out-Null; [U]::mouse_event(1, 1, 0, 0, 0); [U]::mouse_event(1, -1, 0, 0, 0); Wait-Ms 40 }
function Click($x, $y, [switch]$right) { Move-To $x $y; if ($right) { [U]::mouse_event(8,0,0,0,0); [U]::mouse_event(16,0,0,0,0) } else { [U]::mouse_event(2,0,0,0,0); Wait-Ms 30; [U]::mouse_event(4,0,0,0,0) }; Wait-Ms 150 }
function Drag($a, $b, $c, $d) { Move-To $a $b; [U]::mouse_event(2,0,0,0,0); Wait-Ms 40; foreach ($i in 1..8) { Move-To ($a + ($c-$a)*$i/8) ($b + ($d-$b)*$i/8) }; [U]::mouse_event(4,0,0,0,0); Wait-Ms 200 }
function Tap($keys) { $keys = @($keys); foreach ($k in $keys) { [U]::keybd_event($k,0,0,0) }; Wait-Ms 30; foreach ($k in $keys[($keys.Count-1)..0]) { [U]::keybd_event($k,0,2,0) }; Wait-Ms 200 }
function Front { $s = New-Object Text.StringBuilder 200; [U]::GetClassName([U]::GetForegroundWindow(), $s, 200) | Out-Null; "$s" }
$quality = 70; $widest = 1280
function Show-Picture($img, $name) {
  $w = [Math]::Min($widest, $img.Width); $h = [int]($img.Height * $w / $img.Width)
  $small = New-Object Drawing.Bitmap $img, $w, $h
  $m = New-Object IO.MemoryStream
  $c = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
  $p = New-Object Drawing.Imaging.EncoderParameters 1
  $p.Param[0] = New-Object Drawing.Imaging.EncoderParameter ([Drawing.Imaging.Encoder]::Quality, [long]$quality)
  $small.Save($m, $c, $p)
  $t = [Convert]::ToBase64String($m.ToArray())
  for ($i = 0; $i -lt $t.Length; $i += 4000) { "PIC $name " + $t.Substring($i, [Math]::Min(4000, $t.Length - $i)) }
}
function Look($name) {
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $i = New-Object Drawing.Bitmap $b.Width, $b.Height
  $g = [Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0, 0, 0, 0, $i.Size)
  Show-Picture $i $name
}
function Jie($what = "") { if ($what) { Start-Process $exe $what -PassThru -RedirectStandardError "$PWD\err.txt" } else { Start-Process $exe -PassThru -RedirectStandardError "$PWD\err.txt" } }
function Tell($what) { $q = Start-Process $exe $what -PassThru; if (!$q.WaitForExit(3000)) { "'$what' found nobody to tell"; Stop-Process $q } }
$env:JIE_TRACE = 1; $env:JIE_EVENTS = 1
