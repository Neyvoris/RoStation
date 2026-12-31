#!/bin/sh
# Generates the Mesa sources that opengnm-psbc's Makefile forgets to generate.
# Usage: psbc-gen.sh <opengnm-psbc folder>   (Vulkan-Headers must be its sibling)
set -e
cd "$1"
P=${PYTHON:-python3}
F=src/util/format
$P $F/u_format_table.py $F/u_format.yaml --enums > $F/u_format_gen.h
$P $F/u_format_table.py $F/u_format.yaml --header > $F/u_format_pack.h
$P $F/u_format_table.py $F/u_format.yaml > $F/u_format_table.c
$P src/util/format_srgb.py > src/util/format_srgb.c
$P src/util/process_shader_stats.py src/util/shader_stats.rnc src/util/shader_stats.xml > src/util/shader_stats.h
$P src/compiler/builtin_types_h.py src/compiler/builtin_types.h
$P src/compiler/builtin_types_c.py src/compiler/builtin_types.c
A=src/amd/packets
T="$A/cp_pm4_table_data_gfx11.json $A/pm4_it_opcodes_gfx11.h $A/cp_pm4_table_data_gfx12.json $A/pm4_it_opcodes_gfx12.h"
for g in 11 12; do $P $A/parse_cp_pm4_table_data_json.py $T gfx$g packets_h > src/amd/common/amd_cp_packets_gfx$g.h; done
$P src/amd/common/gfx10_format_table.py $F/u_format.yaml src/amd/registers/gfx10-rsrc.json src/amd/registers/gfx11-rsrc.json > src/amd/common/gfx10_format_table.c
X=../Vulkan-Headers/registry/vk.xml
$P src/vulkan/util/vk_struct_type_cast_gen.py --xml $X --out src/vulkan/util/vk_struct_type_cast.h --beta false
$P src/vulkan/util/gen_enum_to_str.py --xml $X --out-c src/vulkan/util/vk_enum_to_str.c --out-h src/vulkan/util/vk_enum_to_str.h --out-d src/vulkan/util/vk_enum_defines.h --beta false
