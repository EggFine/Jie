#!/bin/bash
# Recording on a real Mac; the films go into the log and are looked at elsewhere.
. "$(dirname "$0")/hands.sh"
file() { ls -l "$1" | awk '{print "FILE '"$1"' " $5}'; base64 -i "$1" | tr -d '\n' | fold -w 4000 | sed "s/^/PIC $1 /"; echo; }
echo text > page.txt; open -a TextEdit page.txt; sleep 2; osascript -e 'tell application "TextEdit" to set bounds of window 1 to {60, 60, 760, 500}'; sleep 1
screencapture -x before.jpg; pic before.jpg before
# Something that moves: letters being typed for SECONDS.
busy() { local e=$((SECONDS + $1)); while [ $SECONDS -lt $e ]; do cliclick "t:number $SECONDS "; done; }
# take SECONDS AREA FPS FLAGS FILE : ORDERS...
echo "== the picture, and beeps"
(sleep 4; echo stop) | JIE_TONE=1 "$J" --apart zh take "60 60 640 360" 30 -p one.mp4 > out.txt 2> err.txt & P=$!; sleep 1; cliclick m:200,200 w:300 m:300,250 w:300 m:420,300 w:300; busy 2; wait $P; tail -2 out.txt; head -5 err.txt; file one.mp4
echo "== the newer codec, a pause, sixty a second"
busy 5 & (sleep 2; echo pause; sleep 1; echo go; sleep 1; echo stop) | "$J" --apart zh take "60 60 640 360" 60 -ph two.mp4 > out.txt 2> err.txt; tail -1 out.txt; head -5 err.txt; file two.mp4
echo "== what the Mac plays"
(sleep 1; for i in 1 2 3; do afplay /System/Library/Sounds/Ping.aiff; done) & (sleep 4; echo stop) | "$J" --apart zh take "60 60 640 360" 30 -ps three.mp4 > out.txt 2> err.txt; grep -o 'system=[0-9]*' out.txt | sort | uniq -c | head; tail -1 out.txt; head -5 err.txt; ls -l three.mp4
echo "== the microphone"
(sleep 2; echo stop) | "$J" --apart zh take "0 0 0 0" 30 -m four.m4a > out.txt 2> err.txt; tail -2 out.txt; head -5 err.txt
echo "== the whole screen, kept for later, then cut off"
(sleep 6; echo "save 3 five.mp4"; sleep 1; echo drop) | "$J" --apart zh take "0 0 1024 768" 30 -p never.mp4 60 > out.txt 2> err.txt & P=$!; sleep 4; R=$(pgrep -f 'apart zh take 0 0 1024'); ps -o %cpu=,rss= -p $R; footprint $R 2>/dev/null | grep phys_footprint: ; wait $P; grep -v '^at' out.txt; head -5 err.txt; ls -l five.mp4 never.mp4
echo "== left out"
open -a Calculator; sleep 2; osascript -e 'tell application "System Events" to tell process "Calculator" to set position of window 1 to {300, 120}'; sleep 1
W=$(swift - <<'S' 2>/dev/null
import CoreGraphics
for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]] where (w["kCGWindowOwnerName"] as? String) == "Calculator" { print(w["kCGWindowNumber"]!) }
S
); echo "Calculator is $W"; (sleep 2; echo stop) | "$J" --apart zh take "60 60 640 360" 30 "-p,$(echo $W | tr ' ' ',')" six.mp4 | tail -1; file six.mp4; killall Calculator TextEdit
