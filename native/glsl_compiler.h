// GLSL ES 3.00 text -> PS4 GPU code, on the machine that calls it.
// glslang (GLSL -> SPIR-V) and opengnm-psbc (SPIR-V -> GCN, Mesa's ACO) do the work.
#pragma once
#include <stddef.h>
#include <stdint.h>
#include <string>
#include <vector>

struct RsUniform { std::string name; int offset, size, count, glType; };
struct RsSampler { std::string name; int binding, glType; };
struct RsBlock { std::string name; int binding, size; };	// a uniform block (std140): V# at binding * RS_BINDING_STRIDE

struct RsShader
{
	std::vector<uint8_t> code;			// GCN machine code
	std::vector<uint32_t> regs;			// GnmVsShader/GnmPsShader dwords, like PS4GL's Shader::hdr
	int tableReg = -1;					// user SGPR with the low half of the descriptor table address
	int cbSize = 0, cbBinding = 0;		// ordinary uniforms: bytes and place in the table
	std::vector<RsUniform> uniforms;
	std::vector<RsBlock> blocks;
	std::vector<RsSampler> samplers;	// binding N is at N * RS_BINDING_STRIDE: T# at +0, S# at +32
	std::vector<std::string> ins, outs;	// in attribute / parameter order
	std::vector<int> inLocs;			// GL location of each entry of `ins`
	std::string log;
};
enum { RS_BINDING_STRIDE = 64 };
// Part of the key of compiled shaders kept on disk: change it whenever the compiler's output changes.
#define RS_COMPILER_VERSION "3"

// addressHi: the high 32 bits shared by every descriptor table.
bool RsCompileGlsl( bool vertex, const char *source, uint32_t addressHi, RsShader &out );

// The compiler without OpenGL, for tests. Returns the code size (0 on failure) and a checksum
// of the code and registers, which must be the same on every machine.
extern "C" int rs_compile_check( int vertex, const char *source, uint32_t *sum, char *log, int logCap );
