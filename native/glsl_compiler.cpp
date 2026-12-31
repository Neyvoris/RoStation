#include <stdio.h>
#include "glsl_compiler.h"
#include <algorithm>
#include <string.h>
#include <glslang/Public/ShaderLang.h>
#include <glslang/Public/ResourceLimits.h>
#include <glslang/Include/Types.h>
#include <SPIRV/GlslangToSpv.h>
#include "psbc_compile.h"

namespace
{
const char FETCH_CALL[4] = { 0x00, 0x21, (char)0x80, (char)0xBE };	// s_swappc_b64 s[0:1], s[0:1]

bool Fail( RsShader &o, const std::string &why ) { o.log += why; return false; }

// Names of the live inputs or outputs, ordered by location.
bool Names( glslang::TProgram &p, bool inputs, std::vector<std::string> &to, std::vector<int> *locs, std::string &log )
{
	std::vector<std::pair<int, std::string>> v;
	int n = inputs ? p.getNumPipeInputs() : p.getNumPipeOutputs();
	for ( int i = 0; i < n; i++ )
	{
		const glslang::TObjectReflection &r = inputs ? p.getPipeInput( i ) : p.getPipeOutput( i );
		if ( r.name.compare( 0, 3, "gl_" ) == 0 || r.name.compare( 0, 5, "anon@" ) == 0 ) continue;	// built in
		if ( r.getType()->isMatrix() || r.getType()->isArray() || r.getType()->isStruct() )
		{
			log += "matrix, array and struct inputs/outputs are not supported yet: " + r.name;
			return false;
		}
		v.push_back( { (int)r.getType()->getQualifier().layoutLocation, r.name } );
	}
	std::sort( v.begin(), v.end() );
	for ( auto &e : v ) { to.push_back( e.second ); if ( locs ) locs->push_back( e.first ); }
	return true;
}

// The fetch code loads attribute k of the live ones, so their locations become 0, 1, 2...
void PackInputLocations( std::vector<unsigned> &spv, const std::vector<int> &live )
{
	std::vector<unsigned> inputs;
	for ( int pass = 0; pass < 2; pass++ )
		for ( size_t i = 5; i < spv.size() && spv[i] >> 16; i += spv[i] >> 16 )
		{
			const unsigned op = spv[i] & 0xFFFF;
			if ( pass == 0 && op == 59 && spv[i + 3] == 1 ) inputs.push_back( spv[i + 2] );	// OpVariable Input
			if ( pass == 1 && op == 71 && spv[i + 2] == 30 &&									// OpDecorate Location
			     std::count( inputs.begin(), inputs.end(), spv[i + 1] ) )
				// an unused attribute goes past the live ones and disappears in the compiler
				spv[i + 3] = (unsigned)( std::find( live.begin(), live.end(), (int)spv[i + 3] ) - live.begin() );
		}
}
}

bool RsCompileGlsl( bool vertex, const char *source, uint32_t addressHi, RsShader &out )
{
	static bool s_ready = glslang::InitializeProcess();
	out = RsShader();
	if ( !s_ready ) return Fail( out, "glslang did not start" );
	// Vulkan SPIR-V needs 3.10; every valid 3.00 shader is also a valid 3.10 one.
	if ( strncmp( source, "#version 300 es", 15 ) ) return Fail( out, "only #version 300 es is supported" );

	const EShLanguage stage = vertex ? EShLangVertex : EShLangFragment;
	const EShMessages msg = (EShMessages)( EShMsgSpvRules | EShMsgVulkanRules );
	glslang::TShader sh( stage );
	sh.setStrings( &source, 1 );
	// Android drivers accept `uint * int`, and the client's shaders use it.
	sh.setPreamble( "#extension GL_EXT_shader_implicit_conversions : enable\n" );
	sh.setOverrideVersion( 310 );
	sh.setEnvInput( glslang::EShSourceGlsl, stage, glslang::EShClientVulkan, 100 );
	sh.setEnvInputVulkanRulesRelaxed();						// loose uniforms go to one block
	sh.setEnvClient( glslang::EShClientVulkan, glslang::EShTargetVulkan_1_0 );
	sh.setEnvTarget( glslang::EShTargetSpv, glslang::EShTargetSpv_1_0 );
	sh.setAutoMapLocations( true );
	sh.setAutoMapBindings( true );
	sh.setGlobalUniformBlockName( "rs_globals" );
	sh.setGlobalUniformSet( 0 );
	sh.setGlobalUniformBinding( 0 );
	sh.setShiftBinding( glslang::EResTexture, 1 );
	sh.setShiftBinding( glslang::EResSampler, 1 );
	sh.setShiftBinding( glslang::EResUbo, 1 );
	if ( !sh.parse( GetDefaultResources(), 310, false, msg ) ) return Fail( out, sh.getInfoLog() );
	glslang::TProgram prog;
	prog.addShader( &sh );
	if ( !prog.link( msg ) || !prog.mapIO() ) return Fail( out, prog.getInfoLog() );
	if ( !prog.buildReflection( EShReflectionSeparateBuffers | EShReflectionBasicArraySuffix | EShReflectionIntermediateIO ) )
		return Fail( out, "no reflection" );

	int globals = -1;
	for ( int i = 0; i < prog.getNumUniformBlocks(); i++ )
	{
		const auto &b = prog.getUniformBlock( i );
		if ( b.name == "rs_globals" ) { globals = i; out.cbBinding = b.getBinding() < 0 ? 0 : b.getBinding(); out.cbSize = ( b.size + 15 ) & ~15; continue; }
		if ( b.getBinding() < 1 ) return Fail( out, "no binding for the uniform block " + b.name );
		out.blocks.push_back( { b.name, b.getBinding(), ( b.size + 15 ) & ~15 } );
	}
	for ( int i = 0; i < prog.getNumUniformVariables(); i++ )
	{
		const auto &u = prog.getUniform( i );
		if ( u.offset >= 0 && u.index != globals ) continue;		// a member of a block: its values come from a buffer
		std::string name = u.name.substr( 0, u.name.find( '[' ) );
		if ( name.compare( 0, 11, "rs_globals." ) == 0 ) name = name.substr( 11 );
		if ( u.offset < 0 )
		{
			if ( u.getType()->getBasicType() != glslang::EbtSampler ) return Fail( out, "unsupported uniform " + name );
			out.samplers.push_back( { name, u.getBinding(), u.glDefineType } );
			continue;
		}
		out.uniforms.push_back( { name, u.offset, 0, u.size, u.glDefineType } );
	}
	// A uniform reaches to the next one, padding included: PS4GL clips writes by this size.
	std::vector<int> ends;
	for ( auto &u : out.uniforms ) ends.push_back( u.offset );
	ends.push_back( out.cbSize );
	std::sort( ends.begin(), ends.end() );
	for ( auto &u : out.uniforms ) u.size = *std::upper_bound( ends.begin(), ends.end() - 1, u.offset ) - u.offset;
	if ( !Names( prog, true, out.ins, &out.inLocs, out.log ) ) return false;
	if ( vertex && !Names( prog, false, out.outs, NULL, out.log ) ) return false;

	std::vector<unsigned> spv;
	glslang::SpvOptions so;
	so.disableOptimizer = true;
	glslang::GlslangToSpv( *prog.getIntermediate( stage ), spv, &so );
	if ( vertex ) PackInputLocations( spv, out.inLocs );

	PsbcCompileOptions po = {};
	po.target = PSBC_TARGET_PS4_BASE;						// a PS4 Pro runs the same machine code
	po.stage = vertex ? PSBC_STAGE_VERTEX : PSBC_STAGE_FRAGMENT;
	po.entrypoint = "main";
	po.optimise = true;
	po.address32_hi = addressHi;
	po.vertex_prolog = true;
	PsbcShaderOutput bin = {};
	PsbcResult r = psbc_compile_shader( spv.data(), spv.size() * 4, &po, &bin );
	if ( r != PSBC_RESULT_OK ) return Fail( out, std::string( "GPU code: " ) + psbc_result_string( r ) );

	const uint8_t *b = (const uint8_t *)bin.data, *end = b + bin.size;
	const uint8_t *h = b;
	while ( h + 16 < end && memcmp( h, "Shdr", 4 ) ) h += 4;
	const size_t dw = h[9];
	const uint8_t *code = h + 16 + dw * 4, *stop = code;
	while ( stop + 7 < end && memcmp( stop, "OrbShdr", 7 ) ) stop += 4;
	out.regs.resize( dw );
	memcpy( out.regs.data(), h + 16, dw * 4 );
	out.code.assign( code, stop );
	const size_t fixed = vertex ? 10 : 15;					// dwords before the input slots
	const unsigned nslots = out.regs[0] >> 24;
	const unsigned nin = out.regs[fixed - 1] & 0xFF;
	for ( unsigned i = 0; i < nslots && fixed + i < dw; i++ )
		if ( ( out.regs[fixed + i] & 0xFF ) == 0x1C ) out.tableReg = out.regs[fixed + i] >> 16 & 0xFF;
	psbc_free_output( &bin );

	if ( nin != out.ins.size() )
		return Fail( out, "input count differs between the text and the GPU code" );
	if ( vertex && ( nin == 0 || memcmp( out.code.data(), FETCH_CALL, 4 ) ) )
		return Fail( out, "vertex shaders without attributes are not supported yet" );
	for ( unsigned i = 0; vertex && i < nin; i++ )			// PS4GL's fetch code writes attribute k to v[4+4k]
	{
		const uint32_t s = out.regs[fixed + nslots + i];
		if ( ( s & 0xFF ) != i || ( s >> 8 & 0xFF ) != 4 + 4 * i ) return Fail( out, "unexpected attribute register" );
	}
	const bool resources = out.cbSize > 0 || !out.samplers.empty() || !out.blocks.empty();
	if ( resources && ( out.tableReg < 0 || out.tableReg > 11 ) ) return Fail( out, "no register for the resource table" );
	return true;
}

extern "C" int rs_compile_check( int vertex, const char *source, uint32_t *sum, char *log, int logCap )
{
	RsShader s;
	const bool ok = RsCompileGlsl( vertex != 0, source, 2, s );
	snprintf( log, logCap, "%s", s.log.c_str() );
	uint32_t h = 2166136261u;
	for ( uint8_t b : s.code ) h = ( h ^ b ) * 16777619u;
	for ( uint32_t r : s.regs ) h = ( h ^ r ) * 16777619u;
	*sum = h;
	return ok ? (int)s.code.size() : 0;
}
