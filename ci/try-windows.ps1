# Uses Jie on a real Windows the way a person would, and prints the pictures into the log.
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
function Tap($keys) { foreach ($k in $keys) { [U]::keybd_event($k,0,0,0) }; Wait-Ms 30; foreach ($k in $keys[($keys.Count-1)..0]) { [U]::keybd_event($k,0,2,0) }; Wait-Ms 200 }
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
"screen $([Windows.Forms.Screen]::PrimaryScreen.Bounds)  system $([Environment]::OSVersion.Version)"
"languages for reading: " + (([Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType=WindowsRuntime]::AvailableRecognizerLanguages | ForEach-Object LanguageTag) -join ', ')

$text = 1..120 | ForEach-Object { "Line $_ of a long note, value $(($_ * 7919) % 9973)" }
Set-Content note.txt $text
$n = Start-Process notepad "$PWD\note.txt" -PassThru; Wait-Ms 2500
Look 'desk'

"== choosing, drawing, pinning"
$p = Jie shot; Wait-Ms 1200; "front: $(Front)"
Move-To 400 300; Wait-Ms 300; Look 'choose'
Drag 120 130 760 560; Look 'chosen'
Tap 0x31; Drag 150 180 420 240
Tap 0x33; Drag 600 400 430 250
Tap 0x36; Click 610 410; Tap 0x48; Tap 0x49; Wait-Ms 200; Tap 0x11, 0x0D
Tap 0x38; Drag 150 300 400 340
Look 'drawn'
Tap 0x72; Wait-Ms 600; Look 'pinned'
Drag 400 300 560 200
Click 560 220 -right; Wait-Ms 400; Look 'pin-menu'
Tap 0x1B; Tap 0x43; Wait-Ms 500
"clipboard: " + ([Windows.Forms.Clipboard]::GetDataObject().GetFormats() -join ', ')
if ([Windows.Forms.Clipboard]::ContainsImage()) { $c = [Windows.Forms.Clipboard]::GetImage(); "copied $($c.Width) x $($c.Height)" }
Get-Content err.txt | Select-String 'ms$' | Select-Object -First 12
Get-Content err.txt | Select-String 'Key\(' | Select-Object -Last 8
Tell unpin; Wait-Ms 2500; "one-off gone: $($p.HasExited)"

"== reading text"
$p = Jie ocr; Wait-Ms 1000; Drag 92 125 600 420; Wait-Ms 3000; Look 'read'
Tap 0x11, 0x43; Wait-Ms 500; "read: " + ([Windows.Forms.Clipboard]::GetText() -split "`n" | Select-Object -First 4)
if (!$p.HasExited) { Stop-Process $p }

"== reading Chinese, which this machine has no reader for"
Set-Content zh.txt -Encoding UTF8 '截图软件要小、要快，价格 1299 元起', '第 2 行：设置 → 通用 → 语言与地区', 'Flameshot 12.1 的后台内存是 34 MB，Jie 是 5.7 MB', '会议时间：2027 年 1 月 5 日 14:30，地点 3 楼会议室', 'let width = screen.right() - screen.left();'
Stop-Process $n; $n = Start-Process notepad "$PWD\zh.txt" -PassThru; Wait-Ms 2500
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null; Set-Content $conf 'language = zh'
$p = Jie ocr; Wait-Ms 1000; Drag 92 125 700 420; Wait-Ms 3000; Look 'read-zh'
if (!$p.HasExited) { Stop-Process $p }
Remove-Item $conf
Stop-Process $n; $n = Start-Process notepad "$PWD\note.txt" -PassThru; Wait-Ms 2500

"== staying, shortcut, tray, settings"
$p = Jie; Wait-Ms 1200; $p.Refresh(); "idle memory $([int]($p.WorkingSet64/1KB)) KB, private $([int]($p.PrivateMemorySize64/1KB)) KB"
Tap 0x11, 0x10, 0x31; Wait-Ms 900; "front after shortcut: $(Front)"; Look 'shortcut'
Tap 0x1B; Wait-Ms 400
Tell settings; Wait-Ms 900; Look 'settings'; Tap 0x1B
Tell settings; Wait-Ms 300; Tap 0x1B; Wait-Ms 300

"== long screenshot by itself"
Tell shot; Wait-Ms 900; Drag 110 130 700 560; Tell scroll; Wait-Ms 900; Look 'long-start'
Click 802 528; Wait-Ms 2500; Look 'long-half'; Wait-Ms 14000; Look 'long-end'
Look 'long-board'; Tap 0x11, 0x43; Wait-Ms 1200
if ([Windows.Forms.Clipboard]::ContainsImage()) { $c = [Windows.Forms.Clipboard]::GetImage(); "long $($c.Width) x $($c.Height)" }
$p.Refresh(); "memory after use $([int]($p.WorkingSet64/1KB)) KB, private $([int]($p.PrivateMemorySize64/1KB)) KB"
Get-Content err.txt | Select-String 'overlay|capture' | Select-Object -First 8
Tell quit; Wait-Ms 500; "quit: $($p.HasExited)"
"== a picture for the page"
Set-DisplayResolution -Width 1600 -Height 900 -Force; Wait-Ms 2500
(New-Object -ComObject Shell.Application).MinimizeAll(); Wait-Ms 1200
function Page($name, $lang, $lines, $word) {
  Set-Content $conf "language = $lang"; Set-Content "$name.txt" -Encoding UTF8 $lines
  $n = Start-Process notepad "$PWD\$name.txt" -PassThru; Wait-Ms 2500; $n.Refresh(); [U]::MoveWindow($n.MainWindowHandle, 360, 130, 680, 420, $true) | Out-Null; Wait-Ms 500
  $p = Jie shot; Wait-Ms 1200; Drag 340 110 1060 570
  Tap 0x31; Drag 380 231 634 258; Tap 0x33; Drag 790 330 648 250; Tap 0x36; Click 800 322
  [Windows.Forms.Clipboard]::SetText($word); Tap 0x11, 0x56; Wait-Ms 300; Tap 0x11, 0x0D
  Tap 0x38; Drag 484 304 602 328; Move-To 1400 760; Wait-Ms 600
  $i = New-Object Drawing.Bitmap 1600, 900
  ([Drawing.Graphics]::FromImage($i)).CopyFromScreen(0, 0, 0, 0, $i.Size); $quality = 93; $widest = 1600; Show-Picture $i $name
  if (!$p.HasExited) { Stop-Process $p }; Stop-Process $n
}
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process
Page 'hike' 'zh' ('', '  周六去爬山', '', '  集合：早上 7:30，地铁 2 号线北门', '  带上：水、帽子、充电宝', '  午饭：山顶的面馆，人均 38 元', '', '  联系人：小林  138-0000-0000', '', '  下雨就改到周日，周五晚上 8 点前在群里说一声。') '别迟到'
Page 'hike-en' 'en' ('', '  Hike on Saturday', '', '  Meet: 7:30 at the north gate', '  Bring: water, a hat, a power bank', '  Lunch: noodles at the top', '', '  Call Sam:   (212) 555-0142', '', '  If it rains we go on Sunday. Word comes by 8 on Friday.') 'be on time'
Remove-Item $conf

# Whatever is left holds on to the log and keeps the job from ending.
Get-Process jie, notepad -ErrorAction SilentlyContinue | Stop-Process -Force
