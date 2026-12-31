#!/usr/bin/env bash
# How much two folders of pictures differ: compare.sh BEFORE AFTER [DIFF-FOLDER]
# Times such as "3 ms" change from run to run, so a few hundred pixels are normal.
set -u
[ $# -ge 2 ] || { sed -n '2,3s/^# //p' "$0"; exit 2; }
[ $# -lt 3 ] || mkdir -p "$3"
for before in "$1"/*.png; do
    name=$(basename "$before")
    [ -f "$2/$name" ] || { echo "missing  $name"; continue; }
    pixels=$(magick compare -metric AE -fuzz 3% "$before" "$2/$name" "$([ $# -ge 3 ] && echo "$3/$name" || echo null:)" 2>&1 >/dev/null)
    printf '%8s  %s\n' "${pixels%% *}" "$name"
done
