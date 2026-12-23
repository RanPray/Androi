#!/bin/bash
# The IPA files that open source projects publish themselves, without Apple's encryption, into the folder $1:
# what the UI test imports and opens, small ones first.
mkdir -p "$1" && cd "$1" || exit 1
get() { # name, address
    if curl -fsSL --retry 3 -m 600 -o "$1.part" "$2"; then mv "$1.part" "$1.ipa"; echo "$1: $(stat -c %s "$1.ipa") bytes from $2"
    else rm -f "$1.part"; echo "$1: not downloaded from $2"; fi
}
release() { # name, repository, its file: of the newest release that has one
    local all; all=$(gh api "repos/$2/releases?per_page=15" --jq '.[].assets[].browser_download_url')
    local u; u=$(grep -E "/$3\$" <<< "$all" | head -1)
    if [ -n "$u" ]; then get "$1" "$u"; else echo "$1: no $3 among $(grep -c . <<< "$all") files of $2: $(grep -i 'ipa$' <<< "$all" | head -5 | tr '\n' ' ')"; fi
}
release 1-LiveContainer LiveContainer/LiveContainer 'LiveContainer\.ipa' &
release 2-Feather khcrysalis/Feather 'Feather[^/]*\.ipa' &
release 3-iSH ish-app/ish 'iSH[^/]*\.ipa' &
release 4-PPSSPP hrydgard/ppsspp '[^/]*\.ipa' &
get 5-VLC https://download.videolan.org/pub/videolan/vlc-iOS/3.6.4/VLC-iOS.ipa &
release 6-Swiftgram Swiftgram/Telegram-iOS '[^/]*\.ipa' &
release 7-UTM utmapp/UTM 'UTM-SE\.ipa' &
get 8-RetroArch https://buildbot.libretro.com/stable/1.22.2/apple/ios-arm64/RetroArch.ipa &
wait
