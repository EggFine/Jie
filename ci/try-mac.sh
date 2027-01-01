#!/bin/bash
# Uses Jie on a real Mac the way a person would, and prints the pictures into the log.
J="$PWD/Jie.app/Contents/MacOS/jie"
pic() { sips -s format jpeg -s formatOptions 70 -Z 1280 "$1" --out /tmp/p.jpg >/dev/null && base64 -i /tmp/p.jpg | tr -d '\n' | fold -w 4000 | sed "s/^/PIC $2 /"; echo; }
look() { screencapture -x /tmp/l.png && pic /tmp/l.png "$1"; }
drag() { cliclick -w 60 dd:$1 dm:$2 dm:$3 du:$3; sleep 1; }
export JIE_TRACE=1 JIE_EVENTS=1
sw_vers; system_profiler SPDisplaysDataType | grep -i resolution
{ printf '\xef\xbb\xbf'; for i in $(seq 120); do
  if (( i % 10 == 5 )); then echo "第 $i 行，截图软件要小、要快，价格 $(( i * 7919 % 9973 )) 元"; else echo "Line $i of a long note, value $(( i * 7919 % 9973 ))"; fi
done; } > note.txt
open -a TextEdit note.txt; sleep 4; look desk
"$J" screen -o direct.png; pic direct.png direct
echo "== choosing, drawing, pinning"
"$J" shot 2> err.txt & P=$!; sleep 1.5; cliclick m:400,300; sleep 0.4; look choose
drag 120,130 400,300 760,560; look chosen
cliclick t:1; drag 150,180 300,200 420,240
cliclick t:3; drag 600,400 500,300 430,250
cliclick t:6 c:610,410 t:hi; sleep 0.3; cliclick kd:cmd kp:return ku:cmd; sleep 0.2
cliclick t:8; drag 150,300 300,320 400,340; look drawn
cliclick kd:cmd t:t ku:cmd; sleep 0.8; look pinned; grep -a 'Key(' err.txt | tail -5
drag 400,300 450,280 560,200; cliclick rc:560,220; sleep 0.5; look pin-menu
cliclick kp:esc t:c; sleep 0.8; osascript -e 'clipboard info'
grep -aE 'ms$' err.txt | head -6; grep -a '^window' err.txt; "$J" unpin; sleep 2.5; kill -0 $P 2>/dev/null && echo "one-off still there"
echo "== reading text"
"$J" ocr 2>err.txt & P=$!; sleep 1; drag 95,125 300,300 600,420; sleep 5; look read; cliclick kd:cmd t:c ku:cmd; sleep 0.5; pbpaste | head -4; kill $P
echo "== staying, shortcut, settings"
"$J" 2> err.txt & P=$!; sleep 1.5; ps -o rss= -p $P
"$J" shot; sleep 1; look second; cliclick kp:esc w:250; sleep 0.4
cliclick kd:cmd,shift t:1 ku:cmd,shift; sleep 0.8; look shortcut; cliclick kp:esc
"$J" settings; sleep 1; look settings; cliclick kp:esc w:250; sleep 0.5; look settings-closed; grep -aE 'Command|Esc|Down|Leave|Hotkey|^window|^system' err.txt | tail -12
echo "== long screenshot by itself"
"$J" shot; sleep 1; drag 110,130 300,300 700,560; "$J" scroll; sleep 1; look long-start
cliclick c:802,529; sleep 2.5; look long-half; sleep 16; look long-end; cliclick c:870,529; sleep 1.5; look long-board; cliclick kd:cmd t:c ku:cmd; sleep 1; osascript -e 'clipboard info'
ps -o rss= -p $P; grep -aE 'overlay|capture' err.txt | head -8
"$J" quit; sleep 0.5; kill -0 $P 2>/dev/null && echo "still running"; true
echo "== does the keyboard always arrive"
# First the tool itself: does every key it sends reach an ordinary program?
osascript -e 'tell application "TextEdit" to activate'; sleep 1
for i in $(seq 10); do cliclick kp:return; sleep 0.3; done; sleep 0.5; echo "TextEdit got $(( $(osascript -e 'tell application "TextEdit" to get text of document 1' | wc -l) - 120 )) of 10 without a pause"
for i in $(seq 10); do cliclick kp:return w:250; sleep 0.1; done; sleep 0.5; echo "TextEdit now has $(( $(osascript -e 'tell application "TextEdit" to get text of document 1' | wc -l) - 120 )) of 20"
escs() { grep -ac 'Key(Esc' keys.txt; }
for way in a b d; do
  : > keys.txt; JIE_KEYS=$way "$J" 2>> keys.txt & P=$!; sleep 1.5; r=""
  for i in $(seq 16); do
    n=$(escs); echo "--- try $i" >> keys.txt
    if (( i % 2 )); then "$J" shot; else cliclick kd:cmd,shift t:1 ku:cmd,shift; fi
    sleep 0.7; cliclick kp:esc w:250; sleep 0.3; m=$(escs); r="$r $(( m - n ))"
    (( m == n )) && { cliclick c:20,500; sleep 0.2; cliclick kp:esc kp:esc kp:esc; sleep 0.3; }
  done
  echo "way $way:$r   front $(lsappinfo info -only name "$(lsappinfo front)")"; "$J" quit
done
