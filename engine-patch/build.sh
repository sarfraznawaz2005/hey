#!/bin/sh
# Builds ggml-cpu-haswell.dll with Hey's faster code (only needed when a file here changes; Git Bash, clang from LLVM and the
# Microsoft C++ build tools). CLANG = another folder with clang.
# Use: engine-patch/build.sh <folder with the llama.cpp source of the tag in scripts/common.ps1>
# git clone --depth 1 -b b13526 https://github.com/ggml-org/llama.cpp <folder>
set -e
H=$(cd "$(dirname "$0")" && pwd -W); S=$(cd "$1" && pwd -W)/ggml/src; E="$H/../engine/llama"; O=$(cygpath -m "$(mktemp -d)"); B=${CLANG:-/c/Program Files/LLVM/bin}
cd "$S/../.." && git checkout -- ggml/src/ggml-cpu && git apply "$H/llama.patch"
cp "$H"/hey*.h "$H"/hey.cpp "$S/ggml-cpu/tiled/"
D="-DGGML_BACKEND_DL -DGGML_BACKEND_BUILD -DGGML_BACKEND_SHARED -DGGML_BUILD -DGGML_SHARED -DGGML_USE_CPU_REPACK -DGGML_USE_LLAMAFILE -DGGML_SCHED_MAX_COPIES=4 -DGGML_SSE42 -DGGML_AVX -DGGML_AVX2 -DGGML_FMA -DGGML_F16C -DGGML_BMI2 -DNDEBUG -D_WIN32_WINNT=0x0A00"
# the same C runtime as ggml-base.dll
I="-w -fms-runtime-lib=dll -D_CRT_SECURE_NO_WARNINGS -DNOMINMAX -I$S/../include -I$S -I$S/ggml-cpu"
F="-O3 -msse4.2 -mavx -mavx2 -mfma -mf16c -mbmi2 $I"
cd "$S/ggml-cpu"
for f in ggml-cpu.c ggml-cpu.cpp repack.cpp hbm.cpp quants.c traits.cpp amx/amx.cpp amx/mmq.cpp tiled/tiled.cpp tiled/tiled-kernel.cpp tiled/hey.cpp binary-ops.cpp unary-ops.cpp vec.cpp ops.cpp llamafile/sgemm.cpp arch/x86/quants.c arch/x86/repack.cpp arch/x86/cpu-feats.cpp; do
    case $f in *.c) c=clang s=-std=gnu11;; *) c=clang++ s=-std=gnu++17;; esac
    # this file asks the processor what it can do, so it must run on every processor
    x="$F"; [ $f = arch/x86/cpu-feats.cpp ] && x="-O2 $I"
    "$B/$c" $s $D $x -c $f -o "$O/$(echo $f | tr / _).o" &
    [ $(jobs -r | wc -l) -lt 4 ] || wait -n
done
wait
[ $(ls "$O"/*.o | wc -l) = 19 ] || { echo "a file did not compile"; exit 1; }
# clang links with a .lib, and the engine has only the .dll. Without the LIBRARY line the result does not start
{ echo "LIBRARY ggml-base.dll"; echo EXPORTS; "$B/llvm-readobj" --coff-exports "$E/ggml-base.dll" | sed -n 's/^ *Name: //p' | tr -d '\r'; } > "$O/base.def"
"$B/llvm-lib" -def:"$O/base.def" -out:"$O/base.lib" -machine:x64
"$B/clang++" -shared -fuse-ld=lld -fms-runtime-lib=dll -Wl,-implib:"$O/cpu.lib" -o "$O/ggml-cpu-haswell.dll" "$O"/*.o "$O/base.lib" -ladvapi32
# the tests: the same results as the slow code
cp "$E/ggml-base.dll" "$E/libomp.dll" "$O/"; cd "$O"
for t in test test-attn; do "$B/clang++" -O2 -std=gnu++17 $I -fuse-ld=lld "$H/$t.cpp" cpu.lib base.lib -o $t.exe; done
GGML_CPU_TILED_MM=0 HEY_MM=0 ./test.exe want.bin || { echo "the test does not start"; exit 1; }
./test.exe want.bin check
./test-attn.exe
cp ggml-cpu-haswell.dll "$H/"; cd "$H"; rm -r "$O"; ls -l ggml-cpu-haswell.dll
