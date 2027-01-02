# What the tests on a Mac do with the mouse, and how they show pictures.
J="$PWD/Jie.app/Contents/MacOS/jie"
pic() { sips -s format jpeg -s formatOptions 70 -Z 1280 "$1" --out /tmp/p.jpg >/dev/null && base64 -i /tmp/p.jpg | tr -d '\n' | fold -w 4000 | sed "s/^/PIC $2 /"; echo; }
look() { screencapture -x /tmp/l.png && pic /tmp/l.png "$1"; }
drag() { cliclick -w 60 dd:$1 dm:$2 dm:$3 du:$3; sleep 1; }
export JIE_TRACE=1 JIE_EVENTS=1
