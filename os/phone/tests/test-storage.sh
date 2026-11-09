#!/usr/bin/env bash
# Run in the pinned kernel shell: nix develop .#kernel -c os/phone/tests/test-storage.sh
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
scratch=${WEAVEROS_STORAGE_TEST_DIR:-/mnt/data/agent-scratch/itel-storage}
mkdir -p "$scratch"
cc -std=c99 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  -I"$repo/os/vendor/fatfs" -I"$repo/os/vendor/fpdoom/fpdoom" \
  "$repo/os/phone/tests/storage_test.c" "$repo/os/phone/storage.c" \
  "$repo/os/phone/fatfs.c" "$repo/os/phone/unicode.c" -o "$scratch/storage-test"
for fs in fat16 fat32 exfat; do
  image="$scratch/$fs.img"
  truncate -s 128M "$image"
  case "$fs" in
    fat16) mkfs.fat -F 16 "$image"; type=2;;
    fat32) mkfs.fat -F 32 "$image"; type=3;;
    exfat) mkfs.exfat "$image"; type=4;;
  esac
  # Keep an untouched filesystem for a second run with a real MBR offset.
  cp --sparse=always "$image" "$scratch/$fs-pristine.img"
  "$scratch/storage-test" "$image" "$type"
  case "$fs" in
    fat*) fsck.fat -n "$image";;
    exfat) fsck.exfat -n "$image";;
  esac
  python3 - "$scratch/$fs-pristine.img" "$scratch/$fs-mbr.img" "$fs" <<'PY'
import os, struct, sys
src, dst, kind = sys.argv[1:]
size = os.path.getsize(src)
mbr = bytearray(512)
partition_type = {'fat16': 0x0e, 'fat32': 0x0c, 'exfat': 0x07}[kind]
struct.pack_into('<B3sB3sII', mbr, 446, 0, b'\0'*3, partition_type, b'\0'*3, 2048, size // 512)
mbr[510:] = b'\x55\xaa'
with open(src, 'rb') as source, open(dst, 'wb') as dest:
    dest.write(mbr)
    dest.seek(2048 * 512)
    while chunk := source.read(1024 * 1024):
        dest.write(chunk)
PY
  "$scratch/storage-test" "$scratch/$fs-mbr.img" "$type"
  # Independent check of the filesystem after native operations behind an MBR.
  dd if="$scratch/$fs-mbr.img" of="$scratch/$fs-pristine.img" bs=512 skip=2048 status=none
  case "$fs" in
    fat*) fsck.fat -n "$scratch/$fs-pristine.img";;
    exfat) fsck.exfat -n "$scratch/$fs-pristine.img";;
  esac
  # GPT, as Linux disk tools often create: protective MBR + GPT entry.
  gpt="$scratch/$fs-gpt.img"
  truncate -s 160M "$gpt"
  sgdisk -n 1:2048:+128M -t 1:0700 "$gpt" >/dev/null
  dd if="$scratch/$fs-pristine.img" of="$gpt" bs=512 seek=2048 conv=notrunc status=none
  "$scratch/storage-test" "$gpt" "$type"
  rm "$image" "$scratch/$fs-pristine.img" "$scratch/$fs-mbr.img" "$gpt"
done
