#!/usr/bin/env bash
# Host test of the phone JPEG adapter against ffmpeg reference decodes.
#   nix develop .#kernel -c os/phone/tests/test-image.sh
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
scratch=${WEAVEROS_IMAGE_TEST_DIR:-/mnt/data/agent-scratch/itel-image}
mkdir -p "$scratch"
cd "$scratch"
cc -std=c99 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined \
  "$repo/os/phone/tests/image_test.c" "$repo/os/phone/image.c" \
  "$repo/os/vendor/tjpgd/tjpgd.c" -o image-test
export ASAN_OPTIONS=detect_leaks=0   # FAIL paths exit without freeing
ff() { ffmpeg -loglevel error -y "$@"; }
# Fixtures come from libjpeg-turbo's cjpeg (on PATH via ffmpeg's inputs;
# camera-style sampling). ffmpeg's
# MJPEG encoder writes 1x2 chroma factors that TJpgDec does not support.
src() { ff -f lavfi -i "testsrc2=size=$1" -frames:v 1 "$2.ppm"; }
src 4000x3000 big;  cjpeg -sample 2x2 -outfile big.jpg big.ppm
src 1000x37 wide;   cjpeg -sample 1x1 -outfile wide.jpg wide.ppm
src 320x240 pic
cjpeg -sample 2x2 -outfile h2v2.jpg pic.ppm
cjpeg -sample 2x1 -outfile h2v1.jpg pic.ppm
cjpeg -sample 1x1 -outfile h1v1.jpg pic.ppm
cjpeg -grayscale -outfile gray.jpg pic.ppm
cjpeg -progressive -outfile progressive.jpg pic.ppm
cjpeg -restart 1 -outfile restart.jpg pic.ppm
ff -f lavfi -i testsrc2=size=64x64 -frames:v 1 not-a-jpeg.png
ref() { ff -i "$1" -f rawvideo -pix_fmt rgb24 "$2"; }
for f in h2v2 h2v1 h1v1 gray restart; do ref $f.jpg $f.rgb; done
for f in h2v2 h2v1 h1v1 gray restart; do ./image-test $f.jpg 0 320 240 $f.rgb; done
./image-test big.jpg 0 250 188      # 1/8 by the decoder, then every 2nd pixel
./image-test wide.jpg 0 250 9       # 1/4 by the decoder
./image-test progressive.jpg 2 0 0
# photo.jpg (an ffmpeg encode) samples every component 1x2.
./image-test "$repo/os/phone/tests/photo.jpg" 2 0 0
./image-test not-a-jpeg.png 1 0 0
echo "PASS phone JPEG adapter"
