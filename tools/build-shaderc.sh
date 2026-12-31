#!/bin/sh
# Builds the on-console shader compiler libraries for PS4 into <out>.
# Usage: build-shaderc.sh <folder with glslang, opengnm, opengnm-psbc, Vulkan-Headers, SPIRV-Headers> <out>
# Needs OO_PS4_TOOLCHAIN, clang, llvm-ar, make and Python 3 with mako and pyyaml.
set -e
here=$(cd "$(dirname "$0")" && pwd); src=$(cd "$1" && pwd); mkdir -p "$2"; out=$(cd "$2" && pwd)
make -s -C "$src/opengnm-psbc" -f Makefile.orbis -j"$(nproc)" >/dev/null
llvm-strip -g -o "$out/libpsbc.a" "$src/opengnm-psbc/libpsbc.orbis.a"
g=$src/glslang; o=$out/glslang; mkdir -p "$o/inc/glslang"
printf '#define GLSLANG_VERSION_MAJOR 15\n#define GLSLANG_VERSION_MINOR 4\n#define GLSLANG_VERSION_PATCH 0\n#define GLSLANG_VERSION_FLAVOR ""\n' > "$o/inc/glslang/build_info.h"
T=$OO_PS4_TOOLCHAIN
ls "$g"/glslang/MachineIndependent/*.cpp "$g"/glslang/MachineIndependent/preprocessor/*.cpp "$g"/glslang/GenericCodeGen/*.cpp \
   "$g"/glslang/ResourceLimits/ResourceLimits.cpp "$g"/glslang/OSDependent/Unix/ossource.cpp \
   "$g"/SPIRV/GlslangToSpv.cpp "$g"/SPIRV/InReadableOrder.cpp "$g"/SPIRV/Logger.cpp "$g"/SPIRV/SpvBuilder.cpp "$g"/SPIRV/SpvPostProcess.cpp "$g"/SPIRV/doc.cpp "$g"/SPIRV/disassemble.cpp |
xargs -P"$(nproc)" -I{} sh -c 'f={}; clang++ --target=x86_64-pc-freebsd12-elf -march=btver2 -fPIC -funwind-tables -O2 -w -std=c++17 -D_GNU_SOURCE \
   -isysroot "'"$T"'" -isystem "'"$T"'/include/c++/v1" -isystem "'"$T"'/include" -I"'"$o"'/inc" -I"'"$g"'" -c "$f" -o "'"$o"'/$(basename "$f").o"'
rm -f "$out/libglslang.a"; llvm-ar rcs "$out/libglslang.a" "$o"/*.o
# headers used by native/glsl_compiler.cpp
i=$out/include; mkdir -p "$i/glslang" "$i/SPIRV"
(cd "$g" && tar cf - glslang/Public/*.h glslang/Include/*.h glslang/MachineIndependent/*.h SPIRV/*.h* ) | tar xf - -C "$i"
cp "$src"/opengnm-psbc/libpsbc/*.h "$i"
