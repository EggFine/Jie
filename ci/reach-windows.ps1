# The keyboard alone, and what a screen reader is told.
. "$PSScriptRoot\hands.ps1"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, WindowsBase
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null
[IO.File]::WriteAllText($conf, "guided = yes`nseen_help = yes`nlanguage = zh`nthumb = 0`n")
$A = [Windows.Automation.AutomationElement]; $T = [Windows.Automation.TreeScope]; $all = [Windows.Automation.Condition]::TrueCondition
function Window { $A::FromHandle([U]::GetForegroundWindow()) }
function Told($e) { $c = $e.Current; $r = $c.BoundingRectangle; $p = ($e.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName -replace 'PatternIdentifiers.Pattern' }) -join '+'; "$($c.ControlType.ProgrammaticName -replace 'ControlType.') '$($c.Name)' '$($c.HelpText)' $([int]$r.X),$([int]$r.Y) $([int]$r.Width)x$([int]$r.Height) on=$($c.IsEnabled) keys=$($c.HasKeyboardFocus) $p" }
function Tree { $w = Window; "WINDOW $(Told $w)"; foreach ($e in $w.FindAll($T::Children, $all)) { "  $(Told $e)" } }
function Find($name) { foreach ($e in (Window).FindAll($T::Children, $all)) { if ($e.Current.Name -like $name) { return $e } } }
function Focus { "KEYS $(Told $A::FocusedElement)" }
"SIZE program $((Get-Item $exe).Length)"

"== the settings, by keys"
$p = Jie; Wait-Ms 1500; $p.Refresh(); "MEMORY waiting $([int]($p.WorkingSet64/1KB)) KB"; Tell settings; Wait-Ms 1200; "front: $(Front)"
Tree; Tap 9; Tap 9; Tap 9; Focus; Look 'ring'; Tap 0x0D; Focus; foreach ($i in 1..6) { Tap 9 }; Focus; Tap 0x27; Focus; Tap 0x20; Focus; Look 'chosen'
"== and through the reader"
$e = Find '*圆角*'; Told $e; $s = Find '圆角'; $v = $s.GetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern); "slider $($v.Current.Value)"; $v.SetValue(80); Wait-Ms 400; "slider $($v.Current.Value)"
(Find '录屏').GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Wait-Ms 500; Focus
$box = Find '显示按了什么键'; $o = $box.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern); "toggle $($o.Current.ToggleState)"; $o.Toggle(); Wait-Ms 400; "toggle $($o.Current.ToggleState)"
$r = $box.Current.BoundingRectangle; "under the pointer: $(Told $A::FromPoint((New-Object Windows.Point ($r.X + 5), ($r.Y + 5))))"
(Find '翻译').GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); Wait-Ms 500; Tree; Look 'pressed'; Tap 0x1B; Wait-Ms 400
$p.Refresh(); "MEMORY with a reader $([int]($p.WorkingSet64/1KB)) KB"

"== a screenshot, by keys"
Tell shot; Wait-Ms 1200; "front: $(Front)"; Tree; Drag 200 200 700 500; Wait-Ms 300; Tree; Tap 9; Tap 9; Tap 9; Tap 0x0D; Wait-Ms 200; Focus; Look 'tools'
foreach ($i in 1..10) { Tap 9 }; Focus; Tap 0x0D; Wait-Ms 900
"== the recording bar has the keys"
"front: $(Front)"; Tree; Tap 9; Tap 9; Focus; Look 'bar'; Tap 0x1B; Wait-Ms 500; "front: $(Front)"
"== history"
Tell history; Wait-Ms 1000; Tree; Look 'history'; Tap 0x1B
Get-Content err.txt | Select-String 'jie:|panic'; Tell quit; Wait-Ms 400; Remove-Item $conf
"== strong contrast, as the system is set up"
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Contrast {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct H { public int size; public int flags; public string scheme; }
  [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SystemParametersInfoW")] static extern bool Set(int what, int n, ref H h, int how);
  public static bool Turn(bool on) { var h = new H(); h.size = Marshal.SizeOf(typeof(H)); h.flags = on ? 0x7F : 0x7E; h.scheme = "High Contrast Black"; return Set(0x43, h.size, ref h, 2); }
}
'@
"guided = yes`nseen_help = yes`nlanguage = zh`nthumb = 0`n" | Set-Content -NoNewline $conf
"turned on: $([Contrast]::Turn($true))"; Wait-Ms 4000
$p = Jie; Wait-Ms 1200; Tell settings; Wait-Ms 1200; Look strong; Tap 0x1B; Tell shot; Wait-Ms 1000; Drag 200 200 700 500; Look strongshot; Tap 0x1B; Tap 0x1B
"turned off: $([Contrast]::Turn($false))"; Wait-Ms 3000; Tell settings; Wait-Ms 1200; Look usual; Tell quit; Remove-Item $conf -ErrorAction SilentlyContinue
