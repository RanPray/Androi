#!/bin/sh
# movies.sh <folder> [tones]: the page and its movies, 12 s long: whole, and in fragments with the sound and the pictures apart.
# With "tones" those alone.
set -e
if [ "$2" != tones ]; then cp "$(dirname "$0")/index.html" "$1/"; fi
cd "$1"
# Eight tones an octave apart, each a tenth of the full level, on the left alone: what iOS does to its sound at each volume (ui_test.py, TONES).
T=$(for k in 0 1 2 3 4 5 6 7; do printf '+0.1*sin(2*PI*%d*t+%d)' $((100 << k)) $((k * k)); done)
ffmpeg -y -v error -f lavfi -i "aevalsrc=exprs='0$T|0':s=48000:d=60" -c:a pcm_s16le tones.wav
if [ "$2" = tones ]; then exit; fi
V="-f lavfi -i testsrc=size=640x360:rate=30:duration=12" A="-f lavfi -i sine=440:duration=12"
F="-movflags frag_keyframe+empty_moov+default_base_moof -g 60"
ffmpeg -y -v error $V $A -pix_fmt yuv420p -profile:v baseline -level 3.0 -c:v libx264 -c:a aac -movflags faststart movie.mp4
ffmpeg -y -v error -i movie.mp4 -an -c:v libx264 -profile:v baseline -level 3.0 $F v.mp4
ffmpeg -y -v error -i movie.mp4 -vn -c:a aac $F a.mp4
ffmpeg -y -v error -i movie.mp4 -an -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -b:v 600k $F v9.mp4
ffmpeg -y -v error -i movie.mp4 -vn -c:a libopus -strict -2 $F opus.mp4
