# Translations: a picture of a page into five languages, the system's vault for keys, its network.
. "$PSScriptRoot\hands.ps1"
$conf = "$env:APPDATA\jie\jie.conf"; New-Item -Force -ItemType Directory (Split-Path $conf) | Out-Null
function Setup($talk) { [IO.File]::WriteAllText($conf, "guided = yes`nseen_help = yes`nlanguage = zh`nthumb = 0`ntalk = $talk`n") }
"SIZE program $((Get-Item $exe).Length)"
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
Start-Process $edge "--headless --disable-gpu --hide-scrollbars --screenshot=$PWD\page.png --window-size=980,690 file:///$($PWD -replace '\\','/')/ci/page.html" -Wait; Wait-Ms 1500; "page: $((Get-Item page.png).Length)"
$words = Start-Process python "-I ci\words.py 8123" -PassThru -WindowStyle Hidden -RedirectStandardOutput asked.txt -RedirectStandardError wrong.txt
Wait-Ms 1000

"== keys"
"has: $(& $exe --apart zh key has jie.test | Out-String)"; 'sk-one-two' | & $exe --apart zh key put jie.test | Out-String
"has: $(& $exe --apart zh key has jie.test | Out-String)"; cmdkey /list | Select-String -Context 0,3 'jie'
& $exe --apart zh key drop jie.test | Out-String; "has: $(& $exe --apart zh key has jie.test | Out-String)"
"== the network, encrypted"
'{"service":"other","base":"https://api.github.com","model":"x","key":"none"}' | & $exe --apart zh models | Out-String
'{"service":"other","base":"http://127.0.0.1:8123/v1","model":"x"}' | & $exe --apart zh models | Out-String
'{"service":"other","base":"http://example.com/v1","model":"x","key":"none"}' | & $exe --apart zh models | Out-String
foreach ($to in 'zh-Hans', 'ar', 'hi', 'th', 'uk') {
  "== into $to"
  Setup "{`"on`":true,`"service`":`"other`",`"base`":`"http://127.0.0.1:8123/v1`",`"model`":`"m`",`"sees`":true,`"to`":`"$to`"}"
  $p = Jie 'edit page.png'; Wait-Ms 1500; Tap 0x54; Wait-Ms 5000; Look "into-$to"; Get-Content err.txt | Select-String 'jie:|study|ms$' | Select-Object -First 6
  if ($to -eq 'zh-Hans') { [U]::keybd_event(0x12,0,0,0); Wait-Ms 500; Look 'original'; [U]::keybd_event(0x12,0,2,0); Wait-Ms 300; Look 'back' }
  Stop-Process $p; Wait-Ms 300
}
"== a program of this computer"
New-Item -Force -ItemType Directory tool | Out-Null; Set-Content tool\codex.cmd "@python -I `"$PWD\ci\words.py`" %* 2>`"$PWD\codex.txt`""; $env:PATH = "$PWD\tool;$env:PATH"
Setup '{"on":true,"service":"codex","model":"","sees":true}'
$p = Jie 'edit page.png'; Wait-Ms 1500; Tap 0x54; Wait-Ms 6000; Look 'codex'; Get-Content codex.txt; Get-Content err.txt | Select-String 'jie:'; Stop-Process $p; Wait-Ms 300
"== settings"
$p = Jie; Wait-Ms 1500; $p.Refresh(); "MEMORY waiting $([int]($p.WorkingSet64/1KB)) KB"; Tell settings; Wait-Ms 1000
$b = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea; $x = [int]($b.X + $b.Width/2 - 380); $y = [int]($b.Y + $b.Height/2 - 280)
Click ($x + 78) ($y + 240); Wait-Ms 800; Look 'settings'; Tell quit; Wait-Ms 500
Get-Content asked.txt, wrong.txt; Stop-Process $words; Remove-Item $conf
