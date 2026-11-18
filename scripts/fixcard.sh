#!/bin/sh
# Repair the phone's SD card FAT after it went read-only. Run ON THE PHONE,
# in the foreground, from outside /sdcard:
#
#   scripts/with-phone.sh scripts/phone-push.py scripts/fixcard.sh /tmp/fixcard.sh
#   scripts/with-phone.sh scripts/phone-sh.py --timeout 600 'sh /tmp/fixcard.sh'
#
# Needs a static fsck.fat at /tmp/fsck.fat (dosfstools; push it first).
# The order matters: stop the users of the card, remount rw, turn off ONLY the
# card's swap file (never swapoff -a / swapon -a: other swap may be in use),
# umount, fsck.fat -a -w, mount, swapon the same file, start phoned again.
# If umount fails the card is not checked.
cd /
CARD=/sdcard
SWAP=$CARD/.weaveros/swap
echo "== stop users"
sh $CARD/.weaveros/mocord/phoned stop
touch /tmp/wtui.off                      # keeps the launcher from restarting wtui
killall wtui 2>/dev/null; killall gsmdspd 2>/dev/null
sleep 2
mount -o remount,rw $CARD
swapoff $SWAP && echo "swap off"
for p in /proc/[0-9]*; do
  n=$(ls -l $p/exe $p/cwd $p/fd 2>/dev/null | grep -c sdcard)
  [ "$n" -gt 0 ] && echo "still on card: ${p#/proc/} $(cat $p/comm)"
done
echo "== umount"
umount $CARD || echo "UMOUNT FAILED"
if ! grep -q " $CARD " /proc/mounts; then
  echo "== fsck"
  /tmp/fsck.fat -a -w /dev/mmcblk0 </dev/null; echo "fsck exit $?"
  /tmp/fsck.fat -n /dev/mmcblk0 </dev/null | tail -3   # the second pass must come back clean
fi
echo "== mount"
grep -q " $CARD " /proc/mounts || mount -t vfat -o noatime,utf8,flush,errors=remount-ro /dev/mmcblk0 $CARD
grep " $CARD " /proc/mounts
swapon $SWAP
echo "== restart"
(cd / && setsid gsmdspd </dev/null >/dev/null 2>&1 &)
sh $CARD/.weaveros/mocord/phoned start
rm -f /tmp/wtui.off
sleep 3; pidof wtui mocord gsmdspd
touch $CARD/.weaveros/.rwtest && rm $CARD/.weaveros/.rwtest && echo "CARD WRITABLE"
