# The parts that came with the history: looks, covering up, the picture in the corner, files.
. "$PSScriptRoot\hands.ps1"
$conf = "$env:APPDATA\jie\jie.conf"; $data = "$env:LOCALAPPDATA\jie"
function Setup($lines) { New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null; Set-Content $conf (@('guided = yes') + $lines) }
function Size($p, $when) { $p.Refresh(); "MEMORY $when $([int]($p.WorkingSet64/1KB)) KB, private $([int]($p.PrivateMemorySize64/1KB)) KB" }
"SIZE program $((Get-Item $exe).Length)"
"formats the system writes: $(& $exe --apart en formats | Out-String)"

"== the first start"
$p = Jie; Wait-Ms 1800; Look 'hello'; Tap 0x1B; Wait-Ms 1500; Size $p 'after the greeting'
"rows for the taskbar: $((Get-ChildItem "$env:APPDATA\Microsoft\Windows\Recent\CustomDestinations" -ErrorAction SilentlyContinue).Count)"
Tell quit; Wait-Ms 600; "quit: $($p.HasExited)"

$text = 'Release notes', '', 'Ask sam.lee@example.com or call (212) 555-0142', 'Card 4000 0566 5566 5556, due Friday', 'key sk-proj-Ab3dEf6hIj9kLm2nOp5qRs8tUv1w', '', 'Export is three times faster', 'New users see a short guide'
Set-Content note.txt $text
$n = Start-Process notepad "$PWD\note.txt" -PassThru; Wait-Ms 2500; $n.Refresh(); [U]::MoveWindow($n.MainWindowHandle, 60, 40, 700, 460, $true) | Out-Null
New-Item -Force -ItemType Directory drop | Out-Null; Remove-Item drop\* -ErrorAction SilentlyContinue

"== dragging out, in two ways"
foreach ($way in 'plain', 'front') {
  $env:JIE_DRAG = $way; Setup 'thumb = 20'; $p = Jie; Wait-Ms 1500
  Tell shot; Wait-Ms 900; Drag 80 100 740 430; Tap 0x0D; Wait-Ms 1200
  if (!$e) { Start-Process explorer "$PWD\drop"; Wait-Ms 3000; $e = (New-Object -ComObject Shell.Application).Windows() | Select-Object -Last 1; if ($e) { $e.Left = 60; $e.Top = 60; $e.Width = 560; $e.Height = 420 }; Wait-Ms 500 }
  Move-To 900 640; Wait-Ms 300; [U]::mouse_event(2,0,0,0,0); Wait-Ms 200
  foreach ($i in 1..12) { Move-To (900 - 42*$i) (640 - 25*$i); Wait-Ms 60 }; Look "carry-$way"; [U]::mouse_event(4,0,0,0,0); Wait-Ms 1500
  Get-Content err.txt | Select-String 'hand|dropped' | Select-Object -First 4; Get-Content err.txt | Select-String 'hand|dropped' | Select-Object -Last 4
  Tell quit; Wait-Ms 600
}
@'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$f = New-Object Windows.Forms.Form; $f.FormBorderStyle = 'None'; $f.StartPosition = 'Manual'; $f.TopMost = $true; $f.BackColor = 'Orange'
$f.Location = New-Object Drawing.Point 800, 560; $f.Size = New-Object Drawing.Size 200, 160
$f.Add_QueryContinueDrag({ [Console]::WriteLine("form: $($_.EscapePressed) $($_.KeyState) $($_.Action)") })
$f.Add_MouseMove({ if ($_.Button -eq 'Left') { $d = New-Object Windows.Forms.DataObject; $c = New-Object Collections.Specialized.StringCollection; $c.Add("$PWD\note.txt") | Out-Null; $d.SetFileDropList($c); [Console]::WriteLine("form: ended $($f.DoDragDrop($d, 'Copy'))"); $f.Close() } })
[Windows.Forms.Application]::Run($f)
'@ | Out-File form.ps1
$q = Start-Process powershell '-ExecutionPolicy Bypass -File form.ps1' -PassThru -WindowStyle Hidden -RedirectStandardOutput form.txt; Wait-Ms 4000
Move-To 900 640; Wait-Ms 300; [U]::mouse_event(2,0,0,0,0); Wait-Ms 200
foreach ($i in 1..12) { Move-To (900 - 42*$i) (640 - 25*$i); Wait-Ms 60 }; Look "carry-form"; [U]::mouse_event(4,0,0,0,0); Wait-Ms 1500
Get-Content form.txt | Select-Object -First 4; Get-Content form.txt | Select-Object -Last 4; Stop-Process $q -ErrorAction SilentlyContinue
if ($e) { $e.Quit(); $e = $null }
"dropped: $((Get-ChildItem drop | ForEach-Object { "$($_.Name) $($_.Length)" }) -join '; ')"; Remove-Item drop\* -ErrorAction SilentlyContinue

"== covering, looks, corner"
Setup 'language = zh', 'thumb = 20'
$p = Jie; Wait-Ms 1500; Size $p 'waiting'
Tell shot; Wait-Ms 900; Drag 80 100 740 430; Tap 0x41; Wait-Ms 3500; Look 'covered'
Tap 0x30; Drag 150 330 190 350; Tap 0x46; Tap 0x46; Wait-Ms 500; Look 'dressed'
Tap 0x0D; Wait-Ms 1200; Look 'corner'
Get-Content err.txt | Select-String 'ms$' | Select-Object -First 10
"clipboard: " + ([Windows.Forms.Clipboard]::GetDataObject().GetFormats() -join ', ')
Start-Process explorer "$PWD\drop"; Wait-Ms 3000
$e = (New-Object -ComObject Shell.Application).Windows() | Select-Object -Last 1
if ($e) { $e.Left = 60; $e.Top = 60; $e.Width = 560; $e.Height = 420 }; Wait-Ms 800
Move-To 900 660; Wait-Ms 500; Look 'corner-near'
Move-To 900 640; [U]::mouse_event(2,0,0,0,0); Wait-Ms 100
foreach ($i in 1..12) { Move-To (900 - 42*$i) (640 - 25*$i); Wait-Ms 60 }; Look 'carrying'; [U]::mouse_event(4,0,0,0,0); Wait-Ms 1500
"dropped: $((Get-ChildItem drop | ForEach-Object { "$($_.Name) $($_.Length)" }) -join '; ')"; Look 'dropped'
if ($e) { $e.Quit() }
Get-Content err.txt | Select-String 'jie:|dropped|Down|Up|Leave' | Select-Object -Last 12

"== sharing"
Tell shot; Wait-Ms 900; Drag 80 100 500 300; Tap 0x0D; Wait-Ms 1000; Move-To 900 660; Wait-Ms 400; Look 'corner-two'; Click 880 682; Wait-Ms 2500; Look 'sharing'; Get-Content err.txt | Select-String 'jie:'; Tap 0x1B; Wait-Ms 400
"== what it reads there"
Tell ocr; Wait-Ms 900; Drag 80 100 740 430; Wait-Ms 3500; Tap 0x11, 0x43; Wait-Ms 500; [Windows.Forms.Clipboard]::GetText(); Tap 0x1B; Tap 0x1B; Tap 0x1B

"== history"
Tell history; Wait-Ms 1200; Look 'history'; Tap 0x4E, 0x4F; Wait-Ms 500; Look 'history-find'; Tap 0x1B; Tap 0x1B; Wait-Ms 300

"== settings"
Tell settings; Wait-Ms 1000
$b = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea; $x = [int]($b.X + $b.Width/2 - 380); $y = [int]($b.Y + $b.Height/2 - 280)
foreach ($i in 0..5) { Click ($x + 80) ($y + 80 + 40*$i); Wait-Ms 500; Look "settings-$i" }
Tap 0x1B; Wait-Ms 300; Size $p 'after all that'
Tell quit; Wait-Ms 600; "quit: $($p.HasExited)"

"== the system's menus"
Setup 'language = en', 'file_menu = yes'
$p = Jie; Wait-Ms 1200; Tell settings; Wait-Ms 800; Click ($x + 80) ($y + 280); Wait-Ms 300
# Off and on again: that is what writes them.
Click ($x + 714) ($y + 224); Click ($x + 714) ($y + 224); Wait-Ms 800; Look 'menus'; Tap 0x1B
(Get-ItemProperty 'HKCU:\Software\Classes\SystemFileAssociations\image\shell\Jie\command' -ErrorAction SilentlyContinue).'(default)'
(Get-ItemProperty 'HKCU:\Software\Classes\jie\shell\open\command' -ErrorAction SilentlyContinue).'(default)'
Start-Process 'jie://shot?delay=1'; Wait-Ms 2500; "front after the address: $(Front)"; Look 'address'; Tap 0x1B
Tell quit; Wait-Ms 600

"== leaving out icons and pins"
(New-Object -ComObject Shell.Application).MinimizeAll(); Wait-Ms 1200
Setup 'hide_icons = yes', 'hide_self = yes'
$p = Jie; Wait-Ms 1200; Tell shot; Wait-Ms 900; Drag 300 200 600 400; Tap 0x72; Wait-Ms 800; Look 'pin-and-icons'
Tell screen; Wait-Ms 1500; $c = [Windows.Forms.Clipboard]::GetImage(); if ($c) { Show-Picture $c 'without-them' }; Look 'pin-back'
Tell quit; Wait-Ms 600

"== other kinds of files"
Setup 'format = heic'
& $exe screen -o "$PWD\drop\a.webp"; & $exe screen -o "$PWD\drop\a.heic"; & $exe screen -o "$PWD\drop\a.avif"; & $exe screen -o "$PWD\drop\a.tiff"; & $exe screen -o "$PWD\drop\a.jpg"; Wait-Ms 6000
Get-ChildItem drop | ForEach-Object { "FILE $($_.Name) $($_.Length)" }
$p = Jie "edit `"$PWD\drop\a.jpg`""; Wait-Ms 2500; Look 'jpeg-open'; Tap 0x1B; if (!$p.HasExited) { Stop-Process $p }
Remove-Item $conf
Get-Process jie, notepad -ErrorAction SilentlyContinue | Stop-Process -Force
