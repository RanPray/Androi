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
if [ "${2:-}" = store ]; then  # the first apps of the branch androi-store instead
    G=https://github.com
    get 9-Namida "$G/namidaco/namida-snapshots/releases/download/9.0.0-beta%2B261228186/Namida-v9.0.0-beta-ios.ipa" &
    get a-DevilutionX $G/diasurgical/DevilutionX/releases/download/1.5.5/devilutionx-ios.ipa &
    # 1.0.4 and 1.0.5 do not start: they have no LC_RPATH for libswiftCoreMedia.
    get b-SameBoy $G/LIJI32/SameBoy/releases/download/v1.0.3/sameboy_ios_v1.0.3.ipa &
    get c-Play https://purei.org/downloads/play/stable/0.70/Play.ipa &
    get d-Ready $G/T-Pau/Ready/releases/download/release-1.6.1/Ready-1.6.1.ipa &
    get e-Gopeed $G/GopeedLab/gopeed/releases/download/v1.8.3/Gopeed-v1.8.3-ios.ipa &
    wait
    exit
fi
release 1-LiveContainer LiveContainer/LiveContainer 'LiveContainer\.ipa' &
release 2-Feather khcrysalis/Feather 'Feather[^/]*\.ipa' &
release 3-iSH ish-app/ish 'iSH[^/]*\.ipa' &
release 4-PPSSPP hrydgard/ppsspp '[^/]*\.ipa' &
get 5-VLC https://download.videolan.org/pub/videolan/vlc-iOS/3.6.4/VLC-iOS.ipa &
release 6-Swiftgram Swiftgram/Telegram-iOS '[^/]*\.ipa' &
release 7-UTM utmapp/UTM 'UTM-SE\.ipa' &
get 8-RetroArch https://buildbot.libretro.com/stable/1.22.2/apple/ios-arm64/RetroArch.ipa &
wait
