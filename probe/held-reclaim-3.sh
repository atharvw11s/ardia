set -euo pipefail
key=a7c2b4b517fc
at=$(mktemp -d); url=https://github.com/ardia-browser/ardia/releases/download/engine-$key
for part in "" -symbols; do
  curl -sSfL "$url/ArdiaCore-$key-linux-x64$part.tar.xz" -o "$at/p.tar.xz"; tar -xf "$at/p.tar.xz" -C "$at"; rm "$at/p.tar.xz"
done
chrome=$at/ardiacore-linux-x64/chrome
id=$(readelf -n "$chrome" | grep -oE 'Build ID: [0-9a-f]+' | cut -d' ' -f3)
nm -C "$at/ardiacore-linux-x64-symbols/.build-id/${id:0:2}/${id:2}.debug" > "$at/names" 2>/dev/null
at_name() { awk -v n="$1" 'index($0, " t " n) == 17 && length($0) == length(n) + 19 { print $1; exit }' "$at/names"; }
export INSTANCE=$(at_name 'partition_alloc::MemoryReclaimer::Instance()')
export RECLAIM=$(at_name 'partition_alloc::MemoryReclaimer::Reclaim(int)')
export REGISTER=$(at_name 'partition_alloc::MemoryReclaimer::RegisterPartition(partition_alloc::PartitionRoot*)')
export ALLOCATOR=$(at_name 'allocator_shim::internal::PartitionAllocMalloc::Allocator(unsigned long)')
echo "engine $key instance=$INSTANCE reclaim=$RECLAIM register=$REGISTER allocator=$ALLOCATOR"
cc -O1 -Wall -shared -fPIC -o "$at/held.so" probe/held-reclaim-3.c -lpthread
ldd "$chrome" | grep "not found" && sudo apt-get install -y -q libnss3 libatk-bridge2.0-0 libcups2 libgbm1 libasound2t64 libatspi2.0-0 libxkbcommon0 libpango-1.0-0 libcairo2 > /dev/null || true
bad=0
for round in 1 2 3; do
  echo "round $round"
  HELD_RECLAIM=1 LD_PRELOAD="$at/held.so" "$chrome" || { code=$?; bad=1; echo "round $round: exit $code"; }
done
exit $bad
