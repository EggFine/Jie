#!/bin/bash
# Files that are brighter than white. The machine has no such screen, but the system can
# still tell how bright such a screen would be.
. "$(dirname "$0")/hands.sh"
conf="$HOME/Library/Application Support/jie/jie.conf"; mkdir -p "$(dirname "$conf")"
printf 'guided = yes\nseen_help = yes\nlanguage = zh\nthumb = 0\nbright = yes\n' > "$conf"
swiftc -O ci/light.swift -o light || exit 1
./light show > show.txt 2>&1 & S=$!; sleep 3; cat show.txt
# In pixels from the top: the white window, the one four times as bright, the orange one.
at="300 350 520 350 740 350 20 400 100 10"
for f in plain.png plain.jpg; do time "$J" screen -o $f; done
for f in png jpg heic; do time JIE_LAMP=1 "$J" screen -o lamp.$f; ls -l lamp.$f | awk '{print "SIZE " $9 " " $5}'; done
file lamp.* | sed 's/^/LIGHT /'
for f in plain.png plain.jpg lamp.*; do ./light read $f $at; done
pic lamp.jpg lamp; pic plain.png plain; pic lamp.heic heic
kill $S; rm -f "$conf"; true
