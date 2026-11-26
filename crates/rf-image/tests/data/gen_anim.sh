#!/bin/sh
# Write the animated test files in this folder (needs ImageMagick 7,
# gifsicle and ffmpeg):
#   anim.gif          20 x 16, 4 interlaced frames: transparency, offsets,
#                     disposal none, background, previous, none; 3 plays
#   anim_gif_ref.png  the frames as ImageMagick composites them, stacked
#   anim.png          the same animation as an APNG made by ffmpeg
set -eu
cd "$(dirname "$0")"
t=$(mktemp -d)
magick -size 20x16 gradient:yellow-purple -alpha set \( -size 4x4 xc:none \) -geometry +2+2 -compose copy -composite "$t/f0.png"
magick -size 8x8 xc:red -alpha set \( -size 4x4 xc:none \) -geometry +2+2 -compose copy -composite "$t/f1.png"
magick -size 6x6 xc:blue "$t/f2.png"
magick -size 5x5 xc:lime "$t/f3.png"
magick -loop 3 -dispose none -delay 10 "$t/f0.png" \
    -dispose background -delay 20 \( "$t/f1.png" -repage 20x16+4+4 \) \
    -dispose previous -delay 30 \( "$t/f2.png" -repage 20x16+10+6 \) \
    -dispose none -delay 5 \( "$t/f3.png" -repage 20x16+0+0 \) "$t/a.gif"
gifsicle -i "$t/a.gif" -o anim.gif
magick anim.gif -coalesce -append anim_gif_ref.png
ffmpeg -loglevel error -y -i anim.gif -plays 3 -f apng anim.png
rm -r "$t"
