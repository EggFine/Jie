#!/bin/bash
# The keyboard alone, and what a screen reader is told.
. "$(dirname "$0")/hands.sh"
conf="$HOME/Library/Application Support/jie/jie.conf"; mkdir -p "$(dirname "$conf")"
printf 'guided = yes\nseen_help = yes\nlanguage = zh\nthumb = 0\n' > "$conf"
swiftc -O ci/tree.swift -o tree || exit 1
tab() { for i in $(seq "$1"); do cliclick kp:tab w:120; done; }
ls -l "$J" | awk '{print "SIZE " $5}'
echo "== the settings, by keys"
"$J" 2> err.txt & P=$!; sleep 2; footprint $P 2>/dev/null | grep -i 'phys_footprint:' | head -1
"$J" settings; sleep 1.2; ./tree $P; tab 3; ./tree $P focus; look ring; cliclick kp:return w:300; ./tree $P focus; tab 6; ./tree $P focus; cliclick kp:arrow-right w:200 kp:space w:200; ./tree $P focus; look chosen
echo "== and through the reader"
./tree $P more 圆角; sleep 0.4; ./tree $P | grep Slider; ./tree $P press 录屏; sleep 0.5; ./tree $P focus; ./tree $P press 显示按了什么键; sleep 0.4; ./tree $P | grep CheckBox; ./tree $P press 翻译; sleep 0.5; ./tree $P; look pressed; cliclick kp:esc w:300
echo "== a screenshot, by keys"
"$J" shot; sleep 1.2; ./tree $P; drag 200,200 400,300 700,500; ./tree $P; tab 3; cliclick kp:return w:200; ./tree $P focus; look tools; tab 10; ./tree $P focus; cliclick kp:return; sleep 1
echo "== the recording bar has the keys"
./tree $P; tab 2; ./tree $P focus; look bar; cliclick kp:esc; sleep 0.5; ./tree $P
echo "== history"
"$J" history; sleep 1; ./tree $P; look history; cliclick kp:esc
grep -aE 'jie:|panic' err.txt; "$J" quit; sleep 0.5; kill $P 2>/dev/null; rm -f "$conf"; true
echo "== strong contrast, as the system is set up"
printf 'guided = yes\nseen_help = yes\nlanguage = zh\nthumb = 0\n' > "$conf"
defaults write com.apple.universalaccess increaseContrast -bool true; defaults read com.apple.universalaccess increaseContrast; sleep 2
"$J" settings 2> err.txt & P=$!; sleep 2; look strong; "$J" quit; kill $P 2>/dev/null; rm -f "$conf"
defaults write com.apple.universalaccess increaseContrast -bool false; true
