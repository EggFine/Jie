#!/bin/bash
# Translations: a picture of a page into five languages, the keychain, the system's own translator.
. "$(dirname "$0")/hands.sh"
conf="$HOME/Library/Application Support/jie/jie.conf"; mkdir -p "$(dirname "$conf")"
setup() { printf 'guided = yes\nseen_help = yes\nlanguage = zh\nthumb = 0\ntalk = %s\n' "$1" > "$conf"; }
sw_vers; ls -l "$J" Jie.app/Contents/Frameworks 2>&1 | awk '{print "SIZE " $5, $9}'
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless --disable-gpu --hide-scrollbars --screenshot="$PWD/page.png" --window-size=980,690 "file://$PWD/ci/page.html" 2>/dev/null & C=$!
for i in $(seq 30); do [ -s page.png ] && break; sleep 1; done; sleep 1; kill $C 2>/dev/null; ls -l page.png
python3 -I ci/words.py 8123 > asked.txt 2>&1 & S=$!; sleep 1

echo "== keys"
k() { "$J" --apart zh key "$@"; echo " ($?)"; }
k has jie.test; echo sk-one-two | k put jie.test; k has jie.test; security find-generic-password -a jie.test 2>&1 | grep -E 'svce|acct|could not'; k drop jie.test; k has jie.test
echo "== the network, encrypted"
echo '{"service":"other","base":"https://api.github.com","model":"x","key":"none"}' | "$J" --apart zh models
echo '{"service":"other","base":"http://127.0.0.1:8123/v1","model":"x"}' | "$J" --apart zh models
echo '{"service":"other","base":"http://example.com/v1","model":"x","key":"none"}' | "$J" --apart zh models
echo "== the system's own translator"
(echo '{"service":"apple","to":"zh-Hans","pieces":[{"id":1,"text":"Everything you need to ship faster","kind":"title","room":20}]}'; sleep 45) | "$J" --apart zh ask > own.txt 2>&1 & T=$!
# The first time, the system fetches what it reads with.
wait=14
for to in zh-Hans ar hi th uk; do
  echo "== into $to"
  setup '{"on":true,"service":"other","base":"http://127.0.0.1:8123/v1","model":"m","sees":true,"to":"'$to'"}'
  "$J" edit page.png 2> err.txt & P=$!; sleep 2; cliclick t:t w:250; sleep $wait; wait=6; look "into-$to"; grep -aE 'jie:|study|ms$' err.txt | head -6
  if [ $to = zh-Hans ]; then cliclick kd:alt w:500; look original; cliclick ku:alt w:300; look back; fi
  kill $P; sleep 0.3
done
echo "== a program of this computer"
mkdir -p tool; printf '#!/bin/sh\nexec python3 -I "%s/ci/words.py" "$@" 2> "%s/codex.txt"\n' "$PWD" "$PWD" > tool/codex; chmod +x tool/codex
setup '{"on":true,"service":"codex","model":"","sees":true}'
PATH="$PWD/tool:$PATH" "$J" edit page.png 2> err.txt & P=$!; sleep 2; cliclick t:t w:250; sleep 5; look codex; cat codex.txt; grep -a 'jie:' err.txt; kill $P; sleep 0.3
echo "== settings"
"$J" 2> err.txt & P=$!; sleep 2; footprint $P 2>/dev/null | grep -i 'phys_footprint:' | head -1
"$J" settings; sleep 1; read -r W H < <(osascript -e 'tell application "Finder" to get bounds of window of desktop' | tr -d ',' | awk '{print $3, $4}'); echo "screen $W $H"
cliclick c:$((W/2-380+78)),$((H/2-280+206)) w:500; sleep 0.5; look settings; "$J" quit
echo "== what the system's translator said"; wait $T; cat own.txt; cat asked.txt; kill $S; rm -f "$conf"; true
