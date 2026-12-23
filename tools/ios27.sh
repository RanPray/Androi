#!/bin/bash
# Programs of iOS 27 under androk, for .github/workflows/ios27.yml: from the smallest to launchd. Logs go to logs27/.
if [ "$1" = wait ]; then # for a commit after this one, 25 minutes at most
  old=$(git rev-parse HEAD)
  for _ in $(seq 100); do
    git fetch -q --depth 1 origin androk-dev; new=$(git rev-parse FETCH_HEAD)
    [ "$new" != "$old" ] && break
    sleep 15
  done
  [ "$new" = "$old" ] && exit 0
  echo again=1 >> "$GITHUB_OUTPUT"
  git checkout -q --force "$new" && git log --oneline -1
  (cd androk && cargo build --release) && (cd rust && cargo build --release --bin androi-ci) || exit 1
  exec bash tools/ios27.sh
fi
pkill -KILL androk; rm -rf logs27
mkdir -p logs27
run() { # name, seconds, program and arguments
  local n=$1 t=$2; shift 2
  timeout -s KILL "$t" androk/target/release/androk --root iosroot ${TRACE---trace} --log "logs27/$n.log" "$@" > "logs27/$n.out" 2>&1
  echo "=== $* : exit $?"
  grep -a 'shared cache\|abort\|crashed\|not loaded\|unknown\|not handled' "logs27/$n.log" "logs27/$n.out" | cut -d: -f2- | sort | uniq -c | sort -rn | head -20 | cut -c1-240
  head -c 1500 "logs27/$n.out" | head -20
}
ls iosroot/private/preboot/Cryptexes/OS/System/Library/Caches/com.apple.dyld/ | wc -l
rust/target/release/androi-ci ready iosroot
run tzinit 180 /usr/libexec/tzinit
run vm_stat 60 /usr/bin/vm_stat
# iOS on the GPU's path (lavapipe), with pictures of the screen.
GPU_HOST=tools/gpu-linux/out/gpu-host timeout 330 python3 tools/ios27_boot.py androk/target/release/androk iosroot logs27 240
pkill -KILL androk; pkill -KILL gpu-host
rm -f logs27/*.sock; ls -la logs27
gzip -f logs27/*.log
exit 0
