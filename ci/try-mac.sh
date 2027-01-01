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
"$J" shot; sleep 1; look second; cliclick kp:esc; sleep 0.4
cliclick kd:cmd,shift t:1 ku:cmd,shift; sleep 0.8; look shortcut; cliclick kp:esc
"$J" settings; sleep 1; look settings; cliclick kp:esc; sleep 0.5; look settings-closed; grep -aE 'Command|Esc|Down|Leave|Hotkey|^window|^system' err.txt | tail -12
echo "== does the keyboard always arrive"
escs() { grep -ac 'Key(Esc' err.txt; }
front() { lsappinfo info -only name "$(lsappinfo front)"; }
for i in 1 2 3 4 5 6 7 8 9 10 11 12; do
  n=$(escs); echo "--- try $i" >> err.txt
  if (( i % 2 )); then "$J" shot; how=command; else cliclick kd:cmd,shift t:1 ku:cmd,shift; how=shortcut; fi
  sleep 0.9; (( i % 4 < 2 )) && { screencapture -x /tmp/x.png; how="$how, picture"; }
  f=$(front); cliclick kp:esc; sleep 0.6; m=$(escs); echo "try $i $how: front $f, arrived $(( m - n ))"
  if (( m == n )); then cliclick kp:esc; sleep 0.6; m=$(escs); echo "  again: $(( m - n ))"; (( m == n )) && { cliclick c:20,500; sleep 0.3; cliclick kp:esc kp:esc kp:esc; sleep 0.6; echo "  after a click: $(( $(escs) - n ))"; }; fi
done
sed -n '/--- try 1$/,$p' err.txt | grep -aE '^(---|window|focus|system|Hotkey|Command)' | head -150
echo "== long screenshot by itself"
"$J" shot; sleep 1; drag 110,130 300,300 700,560; "$J" scroll; sleep 1; look long-start
cliclick c:802,529; sleep 2.5; look long-half; sleep 14; look long-board; cliclick kd:cmd t:c ku:cmd; sleep 1; osascript -e 'clipboard info'
ps -o rss= -p $P; grep -aE 'overlay|capture' err.txt | head -8
"$J" quit; sleep 0.5; kill -0 $P 2>/dev/null && echo "still running"; true
