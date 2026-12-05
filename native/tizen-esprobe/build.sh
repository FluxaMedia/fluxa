#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"
log_host="${1:?usage: build.sh <log-host-ip:port>}"

mkdir -p res shared/res
printf '%s\n' "$log_host" > res/log-host.txt
if [ "${2:-}" = experiment ]; then echo latency > res/experiment.txt; else rm -f res/experiment.txt; fi

rm -f res/clip.h264

clip() {
  local out="$1" size="$2" seconds="$3"
  shift 3
  [ -f "res/$out" ] && return
  ffmpeg -hide_banner -loglevel error -f lavfi -i "testsrc2=size=$size:rate=30" -t "$seconds" "$@" "res/$out"
}

h264=(-c:v libx264 -preset veryfast -pix_fmt yuv420p -g 30 -bf 2 -x264-params repeat-headers=1 -bsf:v h264_metadata=aud=insert -f h264)
hevc=(-c:v libx265 -preset veryfast -g 30 -bsf:v hevc_metadata=aud=insert -f hevc)
x265_hdr10='log-level=error:repeat-headers=1:bframes=2:hdr10=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400'
hdr10=(-color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc)

clip h264_720.h264 1280x720 4 -profile:v high "${h264[@]}"
clip h264_2160.h264 3840x2160 2 -profile:v high -level 5.1 "${h264[@]}"
clip h264_1080.h264 1920x1080 4 -profile:v high "${h264[@]}"
clip hevc_nob_2160.h265 3840x2160 2 -pix_fmt yuv420p -profile:v main -x265-params log-level=error:repeat-headers=1:bframes=0 "${hevc[@]}"
clip hevc_720.h265 1280x720 4 -pix_fmt yuv420p -profile:v main -x265-params log-level=error:repeat-headers=1:bframes=2 "${hevc[@]}"
clip h264_10_1080.h264 1920x1080 4 -profile:v high10 -pix_fmt yuv420p10le -c:v libx264 -preset veryfast -g 30 -bf 2 -x264-params repeat-headers=1 -bsf:v h264_metadata=aud=insert -f h264
clip hevc_1080.h265 1920x1080 4 -pix_fmt yuv420p -profile:v main -x265-params log-level=error:repeat-headers=1:bframes=2 "${hevc[@]}"
clip hevc10_1080.h265 1920x1080 4 -pix_fmt yuv420p10le -profile:v main10 "${hdr10[@]}" -x265-params "$x265_hdr10" "${hevc[@]}"
clip hevc_2160.h265 3840x2160 2 -pix_fmt yuv420p -profile:v main -x265-params log-level=error:repeat-headers=1:bframes=2 "${hevc[@]}"
clip hevc10_2160.h265 3840x2160 2 -pix_fmt yuv420p10le -profile:v main10 "${hdr10[@]}" -x265-params "$x265_hdr10" "${hevc[@]}"

if [ ! -f shared/res/fxesprobe1.png ]; then
  ffmpeg -hide_banner -loglevel error -f lavfi -i color=c=0x2a6df4:s=117x117 -frames:v 1 shared/res/fxesprobe1.png
fi

export DOTNET_ROOT="${DOTNET_ROOT:-$HOME/.dotnet}"
export PATH="$DOTNET_ROOT:$PATH"
export DOTNET_CLI_TELEMETRY_OPTOUT=1
dotnet build -c Release
find bin/Release -name '*.tpk'
