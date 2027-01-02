#!/bin/bash
# The parts that came with the history: looks, covering up, the picture in the corner, files.
. "$(dirname "$0")/hands.sh"
conf="$HOME/Library/Application Support/jie/jie.conf"; mkdir -p "$(dirname "$conf")" drop
setup() { { echo 'guided = yes'; printf '%s\n' "$@"; } > "$conf"; }
mem() { echo "MEMORY $1 $(ps -o rss= -p $P) KB, $(footprint $P 2>/dev/null | grep -i 'phys_footprint:' | head -1)"; }
stay() { "$J" 2> err.txt & P=$!; sleep 1.8; }
osascript -e 'tell application "Finder" to get bounds of window of desktop'
ls -l "$J" | awk '{print "SIZE program " $5}'; echo "formats the system writes: $("$J" --apart en formats)"

echo "== the first start"
rm -f "$conf"; stay; look hello; cliclick kp:esc w:250; sleep 1; mem 'after the greeting'; "$J" quit; sleep 0.5; kill -0 $P 2>/dev/null && echo "still running"

printf 'Release notes\n\nAsk sam.lee@example.com or call (212) 555-0142\nCard 4000 0566 5566 5556, due Friday\nkey sk-proj-Ab3dEf6hIj9kLm2nOp5qRs8tUv1w\n\nExport is three times faster\nNew users see a short guide\n' > note.txt
open -a TextEdit note.txt; sleep 3
osascript -e 'tell application "TextEdit" to set bounds of window 1 to {60, 60, 760, 500}'; sleep 0.5
echo "== covering, looks, corner"
setup 'language = zh' 'thumb = 20'; stay; mem waiting
"$J" shot; sleep 1; drag 80,90 400,300 740,430; cliclick t:a w:250; sleep 4; look covered
cliclick t:0 w:250; drag 150,330 170,340 190,350; cliclick t:f w:250 t:f w:250; sleep 0.6; look dressed
cliclick kp:return w:250; sleep 1; look corner; grep -aE 'ms$' err.txt | head -10; osascript -e 'clipboard info'
echo "== what it reads there"
"$J" ocr; sleep 1; drag 80,90 400,300 740,430; sleep 4; cliclick kd:cmd t:c ku:cmd w:250; sleep 0.5; pbpaste; cliclick kp:esc w:250 kp:esc w:250 kp:esc w:250
echo; grep -aE 'vision|code' err.txt; "$J" quit; sleep 0.5
printf '发布说明 2.4\n\n导出快了 3 倍，新用户会看到一页简短的引导。\n联系 sam.lee@example.com，电话 138 0013 8000\n订单 JX-20270102 已发货（顺丰），预计 1 月 5 日到\nlet total = items.iter().sum::<f32>() * 1.05;\n' > zh.txt; open -a TextEdit zh.txt; sleep 2; osascript -e 'tell application "TextEdit" to set bounds of window 1 to {60, 60, 760, 500}'; sleep 0.5
screencapture -x -R 80,90,660,340 t.png; pic t.png chinese
for v in 2 2first 2auto 2autofirst 3; do JIE_VISION=$v "$J" ocr t.png 2> v.txt & V=$!; sleep 3; kill $V; grep -a vision v.txt; done; osascript -e 'tell application "TextEdit" to close window 1'
setup 'language = zh' 'thumb = 30'; open drop; sleep 1.5; osascript -e 'tell application "Finder" to set bounds of window 1 to {60, 80, 620, 480}'; sleep 0.8
read -r W H < <(osascript -e 'tell application "Finder" to get bounds of window of desktop' | tr -d ',' | awk '{print $3, $4}'); echo "screen $W $H"
stay; "$J" shot; sleep 1; drag 80,90 400,300 740,430; cliclick kp:return w:250; sleep 0.8
X=$((W-130)); Y=$((H-130)); cliclick m:$X,$Y w:400; look corner-near
cliclick -w 90 dd:$X,$Y dm:$((X-20)),$((Y-10)) dm:$((X-60)),$((Y-40)) dm:$((X-200)),$((Y-100)) dm:500,350 dm:400,320 dm:390,310; look carrying; cliclick du:390,310 w:300; sleep 1.5; ls -l drop; grep -aE 'jie:|dropped' err.txt; look dropped
echo "== sharing"
"$J" shot; sleep 1; drag 80,90 300,200 500,300; cliclick kp:return w:250; sleep 0.8; cliclick m:$X,$Y w:400; look corner-two; cliclick c:$((W-145)),$((H-97)) w:300; sleep 2; look sharing; sleep 3; look sharing-later; cliclick kp:esc w:250
echo "== history"
"$J" history; sleep 1.2; look history; cliclick t:no w:250; sleep 0.5; look history-find; cliclick kp:esc w:250 kp:esc w:250
echo "== settings"
"$J" settings; sleep 1; look settings
"$J" quit; sleep 0.5
echo "== the system's keys"
setup 'print_key = yes'; stay; cliclick kd:cmd,shift t:4 ku:cmd,shift w:250; sleep 1; look system-key; cliclick kp:esc w:250 kp:esc w:250; "$J" quit; sleep 0.5
echo "== an address, and a file by way of the system"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$PWD/Jie.app"
setup 'language = en'; open "$PWD/Jie.app"; sleep 2; P=$(pgrep -x jie); open 'jie://shot'; sleep 1.5; look address; cliclick kp:esc w:250
"$J" screen -o drop/a.png; open -a "$PWD/Jie.app" drop/a.png; sleep 2; look opened; cliclick kp:esc w:250; "$J" quit; sleep 0.5
echo "== leaving out icons and pins"
touch ~/Desktop/one.txt ~/Desktop/two.txt; osascript -e 'tell application "System Events" to set visible of (every process whose visible is true and name is not "Finder") to false'; osascript -e 'tell application "Finder" to close every window'; sleep 1
setup 'hide_icons = yes' 'hide_self = yes'; stay; "$J" shot; sleep 1; drag 300,200 400,300 600,400; cliclick kd:cmd t:t ku:cmd w:250; sleep 0.8; look pin-and-icons
"$J" screen; sleep 1.5; osascript -e 'set f to open for access POSIX file "/tmp/c.png" with write permission' -e 'write (the clipboard as «class PNGf») to f' -e 'close access f'; pic /tmp/c.png without-them; mem 'after all that'; "$J" quit; sleep 0.5
echo "== other kinds of files"
for e in webp heic avif tiff jpg pdf; do "$J" screen -o drop/b.$e; done; ls -l drop; sips -g pixelWidth -g format drop/b.* 2>&1 | grep -v '^$'
"$J" edit drop/b.heic 2>err.txt & P=$!; sleep 2; look heic-open; cliclick kp:esc w:250; kill $P 2>/dev/null; rm -f "$conf"; killall TextEdit; true
