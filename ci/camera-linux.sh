#!/bin/bash
# The camera on a real Linux: the kernel can make one up (vivid). Pictures go into the log.
J=$PWD/target/release/jie
echo "== no camera"; sleep 3 | timeout 10 "$J" --apart zh lens 200 0 1 1 | head -c 200; echo
sudo apt-get update -qq; sudo apt-get install -y -qq "linux-modules-extra-$(uname -r)" > /dev/null
sudo modprobe vivid n_devs=1 node_types=0x1; sleep 1; ls -l /dev/video*; sudo chmod a+rw /dev/video*
for look in "200 0 1 1" "300 1 0 2"; do
  n=$(( ${look%% *} * ${look%% *} * 4 + 8 )); t=$(date +%s%N)
  (sleep 4) | timeout 10 "$J" --apart zh lens $look > pics.bin 2> err.txt; head -c 300 err.txt
  echo "$look: $(( $(stat -c %s pics.bin) / n )) pictures in $(( ($(date +%s%N) - t) / 1000000 )) ms"
  tail -c "$n" pics.bin | gzip -9 | base64 -w 4000 | sed "s/^/PIC lens-${look%% *}.gz /"; echo
done
echo "== while another program has it"
(sleep 6) | "$J" --apart zh lens 200 0 1 1 > /dev/null & sleep 1; sleep 3 | timeout 10 "$J" --apart zh lens 200 0 1 1 | head -c 200; echo; wait
echo "== clicks and keys, as the kernel sees them"
sudo modprobe uinput; ls /dev/input | tr '\n' ' '; echo
WAYLAND_DISPLAY=nobody timeout 3 "$J" --apart zh hands < /dev/null
sudo python3 -I "$(dirname "$0")/press-linux.py" & sleep 1
(sleep 5) | sudo WAYLAND_DISPLAY=nobody XDG_RUNTIME_DIR=/tmp timeout 9 "$J" --apart en hands; wait
