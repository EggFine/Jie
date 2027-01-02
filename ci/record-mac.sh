#!/bin/bash
# Recording on a real Mac the way people do it: with the bar, the mouse and the keyboard.
. "$(dirname "$0")/hands.sh"
file() { ls -l "$1" | awk '{print "FILE '"$2"' " $5}'; base64 -i "$1" | tr -d '\n' | fold -w 4000 | sed "s/^/PIC $2 /"; echo; }
conf="$HOME/Library/Application Support/jie/jie.conf"; mkdir -p "$(dirname "$conf")"
printf '%s\n' 'guided = yes' 'seen_help = yes' 'language = zh' "folder = $PWD/films" 'film = 30 3 0 -psck' > "$conf"
mem() { echo "MEMORY $1 $(footprint $P 2>/dev/null | grep -i 'phys_footprint:' | head -1)"; }
echo 'Something to film' > page.txt; open -a TextEdit page.txt; sleep 2; osascript -e 'tell application "TextEdit" to set bounds of window 1 to {60, 60, 760, 500}'; sleep 1
export JIE_TONE=1 JIE_SEEN=1; "$J" 2> err.txt & P=$!; sleep 2; mem waiting
echo "== the bar, the camera"
"$J" record; sleep 2.5; drag 100,100 500,300 900,560; cliclick c:470,595 w:300 c:432,595 w:300; sleep 2.5; look ready; grep -a Input err.txt | head -12 | cut -c1-120
drag 190,470 400,300 760,250; drag 330,595 380,620 430,660; cliclick c:804,660 w:300; sleep 1; look count; cliclick c:500,330 w:300; sleep 1.5; look running
echo "== clicks, keys, drawing"
cliclick kd:cmd,shift t:k ku:cmd,shift w:200 dd:300,300 w:300; look click; cliclick du:300,300 w:300
cliclick c:578,660 w:400; drag 200,200 300,350 520,420; look draw; mem recording
echo "== the cutting window"
"$J" record; sleep 4; look cutter; cliclick kp:space w:200; sleep 1; look playing; cliclick kp:space w:200
grep -avE 'Input|ms$|Timer|Wake' err.txt | tail -15
cliclick kp:esc w:300; "$J" history; sleep 1.5; look history; cliclick kp:esc w:300; mem after
f=$(find films "$HOME/Movies" -name '*.mp4' 2>/dev/null | head -1); [ -n "$f" ] && file "$f" film.mp4 || echo "no film"
"$J" quit; killall TextEdit
