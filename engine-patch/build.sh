#!/bin/sh
# Builds ggml-cpu-haswell.dll with Hey's faster reading code (only needed when a file here changes; Git Bash, gcc from mingw-w64).
# Use: engine-patch/build.sh <folder with the llama.cpp source of the tag in scripts/common.ps1>
# git clone --depth 1 -b b13526 https://github.com/ggml-org/llama.cpp <folder>
set -e
H=$(cd "$(dirname "$0")" && pwd); S=$(cd "$1" && pwd)/ggml/src; E="$H/../engine/llama"; O=$(mktemp -d)
cd "$S/../.." && git checkout -- ggml/src/ggml-cpu && git apply "$H/llama.patch"
cp "$H"/hey*.h "$H"/hey.cpp "$S/ggml-cpu/tiled/"
D="-DGGML_BACKEND_DL -DGGML_BACKEND_BUILD -DGGML_BACKEND_SHARED -DGGML_BUILD -DGGML_SHARED -DGGML_USE_CPU_REPACK -DGGML_USE_LLAMAFILE -DGGML_SCHED_MAX_COPIES=4 -DGGML_SSE42 -DGGML_AVX -DGGML_AVX2 -DGGML_FMA -DGGML_F16C -DGGML_BMI2 -DNDEBUG -D_WIN32_WINNT=0x0A00"
I="-w -I$S/../include -I$S -I$S/ggml-cpu"
# -muse-unaligned-vector-move: gcc on Windows does not keep the stack aligned for 32-byte vectors
F="-O3 -msse4.2 -mavx -mavx2 -mfma -mf16c -mbmi2 -Wa,-muse-unaligned-vector-move $I"
cd "$S/ggml-cpu"
for f in ggml-cpu.c ggml-cpu.cpp repack.cpp hbm.cpp quants.c traits.cpp amx/amx.cpp amx/mmq.cpp tiled/tiled.cpp tiled/tiled-kernel.cpp tiled/hey.cpp binary-ops.cpp unary-ops.cpp vec.cpp ops.cpp llamafile/sgemm.cpp arch/x86/quants.c arch/x86/repack.cpp arch/x86/cpu-feats.cpp; do
    case $f in *.c) c="gcc -std=gnu11";; *) c="g++ -std=gnu++17";; esac
    # this file asks the processor what it can do, so it must run on every processor
    x="$F"; [ $f = arch/x86/cpu-feats.cpp ] && x="-O2 $I"
    $c $D $x -c $f -o "$O/$(echo $f | tr / _).o" &
    [ $(jobs -r | wc -l) -lt 3 ] || wait -n
done
wait
[ $(ls "$O" | wc -l) = 19 ] || { echo "a file did not compile"; exit 1; }
g++ -shared -static -s -o "$O/ggml-cpu-haswell.dll" "$O"/*.o "$E/ggml-base.dll" -lpthread
# the test: the same results as the slow code
cp "$E/ggml-base.dll" "$E/libomp.dll" "$O/"; cd "$O"
g++ -O2 $I "$H/test.cpp" ggml-cpu-haswell.dll ggml-base.dll -o test.exe
GGML_CPU_TILED_MM=0 HEY_MM=0 ./test.exe want.bin || { echo "the test does not start"; exit 1; }
./test.exe want.bin check
cp ggml-cpu-haswell.dll "$H/"; cd "$H"; rm -r "$O"; ls -l ggml-cpu-haswell.dll
