#!/bin/bash

# Compiles Redis and measures some commands with it, checking that it does the same
# as when it's compiled with gcc. The best time of several runs is shown, in seconds,
# and how many times as long as with gcc that is. It's downloaded the first time.
#
# Usage: scripts/bench_redis.sh [<compiler> ...]
#
# This tests a release build if no compilers are given. Give more than one to compare
# them. It needs gcc and git, and clang is shown too if it's installed. These can be
# set too:
#
#   JOBS   how many files to compile at once
#   RUNS   how many times to run each, which is 3 by default
#
# The time is what the server's main thread uses itself, without what the kernel does
# for it. One client sends everything which changes the database, so that's in the same
# order each time, and what ends up in there has to be the same too. The server's
# libraries, such as Lua, are compiled by the same compiler.
#
# What gcc and clang compile is kept for next time.

cd "$(dirname "$0")/.." || exit 1

RUNS=${RUNS:-3}
JOBS=${JOBS:-$(nproc)}
REDIS_VERSION=7.2.5
DIR=target/redis
export SOURCE=$DIR/redis-$REDIS_VERSION
SOCKET=$DIR/socket
TIMEFORMAT=%U

# Each has a name, how many requests to send and a command. redis-benchmark puts a
# random number in place of __rand_int__. The later ones use what's already there.
run_workloads() {
    measure set 500000 set key:__rand_int__ value:__rand_int__ \
        && measure get 1000000 get key:__rand_int__ \
        && measure incr 500000 incr counter:__rand_int__ \
        && measure hset 500000 hset hash field:__rand_int__ value \
        && measure sadd 500000 sadd set __rand_int__ \
        && measure zadd 250000 zadd scores __rand_int__ member:__rand_int__ \
        && measure zrange 60000 zrange scores 100 200 \
        && measure rpush 700000 rpush list value:__rand_int__ \
        && measure lrange 20000 lrange list 0 299 \
        && measure sort 10 sort set limit 0 10 \
        && measure lua 40 eval "local t = {}
            for i = 1, 10000 do t[i % 100] = i .. i end
            return #t" 0
}

if [ $# -eq 0 ]; then
    cargo build -r || exit 1
    set -- target/release/asjcc
fi
for cc in "$@"; do
    command -v "$cc" >/dev/null || { echo "There's no compiler called $cc" >&2; exit 1; }
done

download() {
    echo "Downloading Redis $REDIS_VERSION"
    rm -rf $DIR/redis.new
    git -c advice.detachedHead=false clone -q --depth 1 --branch $REDIS_VERSION \
        https://github.com/redis/redis $DIR/redis.new || return 1
    # Redis's own script for this puts in the time and the name of the computer.
    cat >$DIR/redis.new/src/release.h <<'END'
#include "version.h"
#define REDIS_GIT_SHA1 "00000000"
#define REDIS_GIT_DIRTY "0"
#define REDIS_BUILD_ID "asjcc"
#define REDIS_BUILD_ID_RAW REDIS_VERSION REDIS_BUILD_ID REDIS_GIT_DIRTY REDIS_GIT_SHA1
END
    mv $DIR/redis.new "$SOURCE"
}

# Prints the files which Redis's makefile has in a list, such as REDIS_SERVER_OBJ.
files_in() {
    sed -n "s/^$1=//p" "$SOURCE/src/Makefile" | tr ' ' '\n' \
        | sed -n 's|^\([^./][^/]*\)\.o$|src/\1.c|p'
}

libraries() {
    (cd "$SOURCE" && ls deps/hdr_histogram/hdr_histogram.c deps/fpconv/*.c \
        deps/hiredis/{alloc,async,hiredis,net,read,sds,sockcompat}.c)
}

lua() {
    (cd "$SOURCE" && ls deps/lua/src/*.c | grep -v '/\(lua\|luac\|print\)\.c$')
}

# Compiles one file: compile_file <directory> <file> <compiler> [<option>...]
# Returning 255 stops xargs from carrying on with the others.
compile_file() {
    local object=$1/${2//\//_}.o file=$2
    shift 2
    # The libraries expect more from the headers than standard C has.
    [[ $file == deps/* ]] && set -- "$@" -D_GNU_SOURCE
    "$@" -c -o "$object" -DREDIS_STATIC= -DENABLE_CJSON_GLOBAL -DLUA_USE_MKSTEMP \
        -DHDR_MALLOC_INCLUDE='"hdr_redis_malloc.h"' -I"$SOURCE/deps/hiredis" \
        -I"$SOURCE/deps/linenoise" -I"$SOURCE/deps/lua/src" \
        -I"$SOURCE/deps/hdr_histogram" -I"$SOURCE/deps/fpconv" \
        "$SOURCE/$file" >"$object.log" 2>&1 \
        || { echo "FAILED: $* $file"; grep -m 3 error "$object.log"; exit 255; } >&2
}
export -f compile_file

# Compiles the files it reads the names of, and links them:
# compile <program> <compiler> [<option>...]
compile() {
    local program=$1 objects=$1.objects
    shift
    rm -rf "$program" "$objects" && mkdir -p "$objects" || return 1
    xargs -P "$JOBS" -I {} bash -c 'compile_file "$1" "$2" "${@:3}"' _ \
        "$objects" {} "$@" || return 1
    gcc -rdynamic -no-pie -o "$program" "$objects"/*.o -lm -ldl -pthread
}

# Compiles the server, saving how long it took.
compile_server() {
    local program=$DIR/$1
    shift
    rm -f "$program.time"
    { time { files_in REDIS_SERVER_OBJ; libraries; lua; } \
        | compile "$program" "$@" 2>&3; } 3>&2 2>"$program.time.new" \
        && mv "$program.time.new" "$program.time"
}

# Does the same with gcc or clang, if it or how this compiles things has changed.
compile_reference() {
    local name=$1 cc=$2
    { "$cc" --version && declare -f files_in libraries lua compile_file compile \
        compile_server && echo $REDIS_VERSION; } \
        | cksum >"$DIR/$name.key.new"
    if [ ! -s "$DIR/$name.time" ] || ! cmp -s "$DIR/$name.key.new" "$DIR/$name.key"; then
        compile_server "$name" "$cc" -w -O2 || return 1
        mv "$DIR/$name.key.new" "$DIR/$name.key"
    fi
}

# The client is always compiled by gcc.
compile_client() {
    [ -x $DIR/redis-cli ] && [ -x $DIR/redis-benchmark ] && return
    { files_in REDIS_CLI_OBJ; libraries; echo deps/linenoise/linenoise.c; } \
        | compile $DIR/redis-cli gcc -w -O2 \
        && { files_in REDIS_BENCHMARK_OBJ; libraries; } \
        | compile $DIR/redis-benchmark gcc -w -O2
}

client() {
    $DIR/redis-cli -s $SOCKET "$@"
}

processor_time() {
    client info cpu | tr -d '\r' | sed -n 's/^used_cpu_user_main_thread://p'
}

server=
stop_server() {
    [ -n "$server" ] && kill -KILL "$server" && wait "$server"
    server=
} 2>/dev/null
trap stop_server EXIT

start_server() {
    rm -f $SOCKET
    "$1" --port 0 --unixsocket $SOCKET --save '' --appendonly no \
        --enable-debug-command yes >"$1.log" 2>&1 &
    server=$!
    for ((try = 0; try < 100; try++)); do
        [ "$(client ping 2>/dev/null)" == PONG ] && return
        kill -0 $server 2>/dev/null || break
        sleep 0.05
    done
    echo "FAILED: $1 didn't start, and what it printed is in $1.log" >&2
    return 1
}

# Adds the time which the server takes for some requests to a file.
measure() {
    local name=$1 requests=$2 pipeline=64 clients=1 before after
    shift 2
    # With only one client, the times for long replies vary by a factor of three.
    case $name in get | zrange | lrange) clients=20 ;; esac
    # It always sends this many at once, even if that's too many.
    [ "$requests" -lt $pipeline ] && pipeline=1
    # If it sends more than it was asked to, it sometimes says that it was cut off.
    requests=$((requests / pipeline * pipeline))
    before=$(processor_time)
    $DIR/redis-benchmark -s $SOCKET -q -c $clients -P $pipeline -r 100000 --seed 1 \
        -n "$requests" "$@" >$DIR/redis-benchmark.log 2>&1 \
        || { echo "FAILED: $name" >&2; return 1; }
    after=$(processor_time)
    echo "$name $program $before $after" >>$DIR/times.txt
}

# Runs everything once with a server.
run() {
    local program=$1
    start_server "$DIR/$program" || return 1
    client <benches/redis.txt >"$DIR/$program.txt" 2>&1
    run_workloads || return 1
    client debug digest >>"$DIR/$program.txt"
    stop_server
}

mkdir -p $DIR || exit 1
set -o pipefail
[ -d "$SOURCE" ] || download || exit 1
compile_client || exit 1

programs=(gcc)
titles=("gcc -O2")
compile_reference gcc gcc || exit 1
if command -v clang >/dev/null; then
    programs+=(clang)
    titles+=("clang -O2")
    compile_reference clang clang || exit 1
fi
idx=0
for cc in "$@"; do
    idx=$((idx + 1))
    [ $# -gt 1 ] && echo "asjcc$idx is $cc"
    for level in -O1 -O2; do
        compile_server "asjcc$idx$level" "$cc" $level || exit 1
        programs+=("asjcc$idx$level")
        titles+=("asjcc$([ $# -gt 1 ] && echo $idx) $level")
    done
done

# The compilers take turns, in case the computer is slower for some of the time.
rm -f $DIR/times.txt
for ((i = 0; i < RUNS; i++)); do
    for program in "${programs[@]}"; do
        run "$program" || exit 1
    done
done

printf '%-8s' ''
printf '%14s' "${titles[@]}"
echo
awk -v programs="${programs[*]}" '
    { time = $4 - $3; key = $1 FS $2 }
    !($1 in seen) { seen[$1]; names[++nr_names] = $1 }
    !(key in best) || time < best[key] { best[key] = time }
    END {
        nr = split(programs, program)
        for (i = 1; i <= nr_names; i++) {
            printf "%-8s", names[i]
            gcc = best[names[i] FS "gcc"]
            for (j = 1; j <= nr; j++) {
                time = best[names[i] FS program[j]]
                printf "%8.3f %4.2fx", time, gcc ? time / gcc : 0
            }
            print ""
        }
    }' $DIR/times.txt

failed=0
sizes= times= results=
for program in "${programs[@]}"; do
    result=same
    cmp -s "$DIR/$program.txt" $DIR/gcc.txt || result=DIFFERENT failed=1
    results+=$(printf '%14s' $result)
    times+=$(printf '%14s' "$(<"$DIR/$program.time")")
    sizes+=$(printf '%14s' "$(size "$DIR/$program" | awk 'NR == 2 { print $1 }')")
done
printf '%-8s%s\n' compile "$times" size "$sizes" results "$results"
exit $failed
