// PS4GL_GNM: OpenGL ES-подобный драйвер для PS4 прямо на GNM, без SDK Sony.
//
// Функции glXxx складывают состояние, а при рисовании пишут команды видеокарте (PM4)
// в буфер кадра. Кадр целиком отправляется в ps4glSwapBuffers. Шейдеры заранее собраны
// на ПК (tools/shadersbC.py) и приходят через glShaderBinary.
//
// Лицензия: MIT (см. LICENSE).
#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include <string.h>
#include <math.h>
#include <stdint.h>
#include <sys/stat.h>
#include <unistd.h>
#include <orbis/libkernel.h>
#include <orbis/VideoOut.h>
#include <orbis/GnmDriver.h>
#include <orbis/SystemService.h>
#include <iterator>
#include <smmintrin.h>
#include <map>
#include <vector>
#include <string>
#include "glsl_compiler.h"
#include <pthread.h>
#include "ps4gl.h"
#include "gen/ps4gl_fetch.h"
#include "gen/ps4gl_builtin_shaders.h"

// ---- журнал ----
static Ps4glLogFn s_logFn;
void ps4glSetLogCallback( Ps4glLogFn fn ) { s_logFn = fn; }
void ps4glLog( const char *fmt, ... )
{
	char line[512];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( line, sizeof( line ), fmt, ap );
	va_end( ap );
	if ( s_logFn ) { s_logFn( line ); return; }
	static bool s_started;
	if ( !s_started ) { mkdir( "/data/ps4gl", 0777 ); unlink( "/data/ps4gl/log.txt" ); s_started = true; }
	FILE *f = fopen( "/data/ps4gl/log.txt", "a" );
	if ( f ) { fprintf( f, "%s\n", line ); fclose( f ); }
}

// ---- числа OpenGL ES 3, которых нет в gl2.h ----
#define GL_ALREADY_SIGNALED_ 0x911A
#define GL_SIGNALED_ 0x9119
#define GL_SYNC_STATUS_ 0x9114
#define GL_FRAMEBUFFER_BINDING_ 0x8CA6
#define GL_MAX_SAMPLES_ 0x8D57
#define GL_MAX_DRAW_BUFFERS_ 0x8824
#define GL_MAX_COLOR_ATTACHMENTS_ 0x8CDF
#define GL_NUM_EXTENSIONS_ 0x821D
#define GL_MAJOR_VERSION_ 0x821B
#define GL_MINOR_VERSION_ 0x821C
#define GL_MAX_3D_TEXTURE_SIZE_ 0x8073
#define GL_MAX_ARRAY_TEXTURE_LAYERS_ 0x88FF

// ---- glGetError: хранится первая ошибка, пока программа её не прочитает ----
static GLenum s_glError = GL_NO_ERROR;
// RoStation: каждое место, где возникла ошибка, один раз попадает в журнал
static void GlErrorAt( GLenum e, const char *fn, int line )
{
	if ( s_glError == GL_NO_ERROR ) s_glError = e;
	static uint8_t s_seen[8192 / 8];
	static int s_said;
	if ( s_said >= 60 || line >= 8192 || ( s_seen[line / 8] >> ( line & 7 ) & 1 ) ) return;
	s_seen[line / 8] |= 1u << ( line & 7 ); s_said++;
	ps4glLog( "ps4gl: error %x in %s, line %d", e, fn, line );
}
#define GlError( e ) GlErrorAt( e, __func__, __LINE__ )

static const int SCREEN_W = 1920, SCREEN_H = 1080;

// =====================================================================
// Устройство: VideoOut, прямая память, буфер команд, показ кадра
// =====================================================================
static int s_video = -1;
static bool s_noGpu;									// RoStation: проверка без видеокарты (эмулятор): команды пишутся, но не отправляются
static OrbisKernelEqueue s_flipQueue;
static uint8_t *s_pool, *s_poolEnd;					// прямая память видеокарты (пул)
static uint32_t *s_fb[3];								// кадры на экран (BGRA, линейные): тройная буферизация
static int s_fbIdx;										// в какой из трёх рисуем этот кадр
static int s_flipsPending;								// отправлено на показ, но ещё не показано
static uint32_t s_ctxShadow[0x400];
static uint8_t s_ctxValid[0x400];
static uint32_t *s_dcb[2];								// буферы команд
static const size_t DCB_BYTES = 16u << 20;
static uint32_t *s_cmd;									// куда пишем команды текущего кадра
static uint32_t *s_cmdStart;							// начало ещё не отправленной части кадра
static int s_back;										// какой кадр сейчас рисуем
static int s_frame;
static bool s_clearedBackThisFrame;
static uint32_t s_lastClearBGRA = 0xFF000000u;

// ---- распределитель видеопамяти: свободные куски по адресу, первый подходящий ----
static std::map<uintptr_t, size_t> s_free;				// начало -> размер
static size_t s_gpuUsed, s_gpuPeak;
struct PendingFree { void *p; size_t size; int frame; };
static std::vector<PendingFree> s_pendingFree;			// освободить, когда видеокарта закончит кадр

// свободные куски: по адресу (для слияния) и по размеру (быстрый поиск)
static std::multimap<size_t, uintptr_t> s_freeBySize;
static void FreeInsert( uintptr_t p, size_t n ) { s_free[p] = n; s_freeBySize.insert( { n, p } ); }
static void FreeErase( std::map<uintptr_t, size_t>::iterator it )
{
	auto r = s_freeBySize.equal_range( it->second );
	for ( auto j = r.first; j != r.second; ++j ) if ( j->second == it->first ) { s_freeBySize.erase( j ); break; }
	s_free.erase( it );
}

static void *GpuAlloc( size_t bytes, size_t align )
{
	if ( align < 256 ) align = 256;
	bytes = ( bytes + 255 ) & ~(size_t)255;
	// самый маленький подходящий кусок (с запасом на выравнивание — проверяем несколько)
	for ( auto j = s_freeBySize.lower_bound( bytes ); j != s_freeBySize.end(); ++j )
	{
		uintptr_t start = j->second, end = start + j->first;
		uintptr_t p = ( start + align - 1 ) & ~(uintptr_t)( align - 1 );
		if ( p + bytes > end ) continue;
		FreeErase( s_free.find( start ) );
		if ( p > start ) FreeInsert( start, p - start );
		if ( p + bytes < end ) FreeInsert( p + bytes, end - ( p + bytes ) );
		s_gpuUsed += bytes;
		if ( s_gpuUsed > s_gpuPeak ) s_gpuPeak = s_gpuUsed;
		return (void *)p;
	}
	GlError( GL_OUT_OF_MEMORY );
	ps4glLog( "ps4gl: out of video memory (asked %llu bytes, used %llu MiB)", (unsigned long long)bytes,
	              (unsigned long long)( s_gpuUsed >> 20 ) );
	return NULL;
}

static void GpuFree( void *ptr, size_t bytes )
{
	if ( !ptr ) return;
	bytes = ( bytes + 255 ) & ~(size_t)255;
	uintptr_t p = (uintptr_t)ptr;
	s_gpuUsed -= bytes;
	auto next = s_free.lower_bound( p );
	if ( next != s_free.end() && next->first == p + bytes ) { bytes += next->second; auto n2 = std::next( next ); FreeErase( next ); next = n2; }
	if ( next != s_free.begin() )
	{
		auto prev = std::prev( next );
		if ( prev->first + prev->second == p ) { uintptr_t ps = prev->first; size_t pn = prev->second; FreeErase( prev ); FreeInsert( ps, pn + bytes ); return; }
	}
	FreeInsert( p, bytes );
}

static int s_frameNo;									// номер кадра (растёт на каждом показе)
// Видеокарта могла ещё не выполнить команды текущего кадра — освободим после показа.
// RoStation: трафарет (stencil) лежит отдельно от глубины, 1 байт на пиксель, плитки те же.
// Память выделяется при первом использовании, ключ — адрес буфера глубины.
static std::map<void *, std::pair<void *, size_t>> s_stencils;
static void GpuFreeLater( void *p, size_t bytes )
{
	if ( !p ) return;
	s_pendingFree.push_back( { p, bytes, s_frameNo } );
	auto it = s_stencils.find( p );
	if ( it == s_stencils.end() ) return;
	s_pendingFree.push_back( { it->second.first, it->second.second, s_frameNo } );
	s_stencils.erase( it );
}
static void *StencilOf( void *depth, size_t bytes, bool make )
{
	auto it = s_stencils.find( depth );
	if ( it != s_stencils.end() ) return it->second.first;
	if ( !make || !depth ) return NULL;
	void *m = GpuAlloc( bytes, 0x10000 );
	if ( !m ) return NULL;
	memset( m, 0, bytes );
	s_stencils[depth] = { m, bytes };
	return m;
}
struct StencilFace { uint32_t func = 0x0207, read = 0xFF, write = 0xFF, ops[3] = { 0x1E00, 0x1E00, 0x1E00 }; int ref = 0; };
static StencilFace s_st[2];								// лицевая сторона, обратная
static int s_clearStencil;

static void *PoolAlloc( size_t bytes, size_t align ) { return GpuAlloc( bytes, align ); }

static inline uint32_t Pkt3( uint32_t op, uint32_t body ) { return 0xC0000000u | ( ( body - 1 ) << 16 ) | ( op << 8 ); }
static void DrawInit();
static void DrawFrameReset();
static void FlushCaches();
static int s_frameDrawsFb0;

// DMA_DATA: заполнить память числом (до 2 МБ за пакет)
static void DmaFill( void *dst, uint32_t value, size_t bytes )
{
	for ( size_t o = 0; o < bytes; o += 1024 * 1024 )
	{
		uint32_t n = (uint32_t)( bytes - o < 1024 * 1024 ? bytes - o : 1024 * 1024 );
		uint64_t a = (uint64_t)(uintptr_t)( (char *)dst + o );
		*s_cmd++ = 0xC0055000u;
		*s_cmd++ = ( 1u << 31 ) | ( 2u << 29 );
		*s_cmd++ = value;
		*s_cmd++ = 0;
		*s_cmd++ = (uint32_t)a;
		*s_cmd++ = (uint32_t)( a >> 32 );
		*s_cmd++ = n & 0x1FFFFF;
	}
}

static void BeginFrameCommands()
{
	// всё, что освободили до прошлого показа, видеокарта уже отработала
	size_t keep = 0;
	for ( size_t i = 0; i < s_pendingFree.size(); i++ )
		if ( s_pendingFree[i].frame < s_frameNo - 1 ) GpuFree( s_pendingFree[i].p, s_pendingFree[i].size );
		else s_pendingFree[keep++] = s_pendingFree[i];
	s_pendingFree.resize( keep );
	s_cmd = s_cmdStart = s_dcb[s_back];
	s_cmd += sceGnmDrawInitDefaultHardwareState350( s_cmd, 256 );
	DrawFrameReset();
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );
	s_clearedBackThisFrame = false;
}

static struct { uint64_t wait, words, copied; uint32_t copies, late, draws, instanced; } s_perf;	// RoStation: для отчёта
static void *s_screenDepth;								// буфер глубины экрана (FBO 0), Z32F

// Суперсэмплинг: FBO 0 рисуется в буфер 3840x2160, а при показе сжимается до 1080p.
// Ровно вдвое по каждой стороне: линейный фильтр в центре пикселя экрана попадает точно
// между четырьмя пикселями буфера и даёт их среднее. Программа по-прежнему видит 1920x1080.
static int s_ssScale = 1, s_ssWanted = 1;				// сейчас и со следующего кадра
static void *s_ssColor, *s_ssDepth;
static void ResolveSupersampling();

void ps4glSetSupersampling( int scale ) { s_ssWanted = scale == 2 ? 2 : 1; }
int ps4glGetSupersampling( void ) { return s_ssScale; }
int ps4glIsProMode( void ) { return sceKernelIsNeoMode() ? 1 : 0; }

// меняем только между кадрами: внутри кадра все рисования идут в одну цель
static void ApplySupersampling()
{
	if ( s_ssWanted == s_ssScale )
		return;
	if ( s_ssWanted > 1 && !s_ssColor )
	{
		const size_t bytes = (size_t)SCREEN_W * s_ssWanted * SCREEN_H * s_ssWanted * 4;
		void *color = GpuAlloc( bytes, 0x10000 ), *depth = color ? GpuAlloc( bytes, 0x10000 ) : NULL;
		if ( !depth )
		{
			GpuFree( color, bytes );
			s_ssWanted = 1;
			ps4glLog( "ps4gl: not enough video memory for supersampling" );
			return;
		}
		s_ssColor = color;
		s_ssDepth = depth;
	}
	s_ssScale = s_ssWanted;
	ps4glLog( "ps4gl: rendering at %dx%d", SCREEN_W * s_ssScale, SCREEN_H * s_ssScale );
}

int ps4glInit( size_t videoPoolBytes )
{
	if ( s_video >= 0 )
		return 1;
	sceSystemServiceHideSplashScreen();
	s_video = sceVideoOutOpen( ORBIS_VIDEO_USER_MAIN, ORBIS_VIDEO_OUT_BUS_MAIN, 0, 0 );
	if ( s_video < 0 )
	{
		ps4glLog( "ps4gl: sceVideoOutOpen failed: %x", s_video );
		return 0;
	}
	sceKernelCreateEqueue( &s_flipQueue, "ps4gl flip" );
	sceVideoOutAddFlipEvent( s_flipQueue, s_video, 0 );

	// пул прямой памяти для видеокарты: кадры, буферы, шейдеры, текстуры, цели рендера
	const size_t align = 0x200000;
	size_t poolBytes = videoPoolBytes ? videoPoolBytes : (size_t)1 << 30;
	poolBytes = ( poolBytes + align - 1 ) & ~( align - 1 );
	off_t off = 0;
	int ra = sceKernelAllocateDirectMemory( 0, sceKernelGetDirectMemorySize(), poolBytes, align, 3, &off );
	void *mem = NULL;
	int rm = ra < 0 ? -1 : sceKernelMapDirectMemory( &mem, poolBytes, 0x33, 0, off, align );
	if ( !mem )
	{
		ps4glLog( "ps4gl: no video memory (%llu MiB): allocate %x, map %x", (unsigned long long)( poolBytes >> 20 ), ra, rm );
		return 0;
	}
	s_pool = (uint8_t *)mem;
	s_poolEnd = s_pool + poolBytes;
	FreeInsert( (uintptr_t)s_pool, poolBytes );

	const size_t fbBytes = (size_t)SCREEN_W * SCREEN_H * 4;
	for ( int i = 0; i < 3; i++ )
	{
		s_fb[i] = (uint32_t *)PoolAlloc( fbBytes, 0x10000 );
		memset( s_fb[i], 0, fbBytes );
	}
	s_screenDepth = PoolAlloc( fbBytes, 0x10000 );
	for ( int i = 0; i < 2; i++ ) s_dcb[i] = (uint32_t *)PoolAlloc( DCB_BYTES, 0x1000 );
	OrbisVideoOutBufferAttribute attr;
	sceVideoOutSetBufferAttribute( &attr, 0x80000000, 1, 0, SCREEN_W, SCREEN_H, SCREEN_W );
	int rr = sceVideoOutRegisterBuffers( s_video, 0, (void **)s_fb, 3, &attr );
	sceVideoOutSetFlipRate( s_video, 0 );
	ps4glLog( "ps4gl: started, video pool %llu MiB, display buffers registered: %d", (unsigned long long)( poolBytes >> 20 ), rr );
	ps4glLog( "ps4gl: PS4 Pro mode: %s", ps4glIsProMode() ? "on" : "off" );
	s_back = 0; s_fbIdx = 0; s_flipsPending = 0;
	DrawInit();
	ApplySupersampling();
	BeginFrameCommands();
	return 1;
}

static void TexCount();
void ps4glSwapBuffers( void )
{
	if ( s_video < 0 )
		return;
	FlushCaches();
	// в этот кадр ничего не рисовали: иначе на экран попал бы один из старых кадров
	if ( !s_clearedBackThisFrame && !s_frameDrawsFb0 )
		DmaFill( s_fb[s_fbIdx], s_lastClearBGRA, (size_t)SCREEN_W * SCREEN_H * 4 );
	else if ( s_ssScale > 1 )
		ResolveSupersampling();
	s_frameDrawsFb0 = 0;
	// заготовка для показа: последние 64 слова — NOP с меткой PrepareFlip,
	// без неё sceGnmSubmitAndFlipCommandBuffers возвращает ошибку
	s_cmd[0] = 0xC03E1000u;
	s_cmd[1] = 0x68750777u;
	for ( int k = 2; k < 64; k++ ) s_cmd[k] = 0;
	s_cmd += 64;
	__sync_synchronize();
	void *addrs[1] = { s_cmdStart };
	uint32_t sizes[1] = { (uint32_t)( ( s_cmd - s_cmdStart ) * 4 ) };
	int rs = s_noGpu ? 0 : sceGnmSubmitAndFlipCommandBuffers( 1, addrs, sizes, NULL, NULL, s_video, s_fbIdx, ORBIS_VIDEO_OUT_FLIP_VSYNC, s_frame );
	sceGnmSubmitDone();
	if ( rs != 0 )
	{
		static int s_said;
		if ( s_said++ < 10 ) ps4glLog( "ps4gl: frame %d: submit failed: %x", s_frame, rs );
	}
	// внахлёст: пока видеокарта рисует этот кадр, процессор считает следующий —
	// ждём показа только предыдущего (в очереди на показ не больше одного кадра)
	if ( !s_noGpu ) s_flipsPending++;
	const uint64_t waitFrom = sceKernelGetProcessTime();
	int tries = 0;
	while ( s_flipsPending > 1 )
	{
		OrbisKernelEvent ev;
		int n = 0;
		uint32_t timeout = 500000;
		int rw = sceKernelWaitEqueue( s_flipQueue, &ev, 1, &n, &timeout );
		// RoStation: кадр может рисоваться дольше полусекунды. Не дождавшись, мы переписали бы его данные.
		if ( ( rw < 0 || n <= 0 ) && ++tries < 10 ) continue;
		if ( rw < 0 || n <= 0 ) { ps4glLog( "ps4gl: a frame was not shown within 5 s" ); s_flipsPending = 0; break; }
		s_flipsPending--;
	}
	s_perf.wait += sceKernelGetProcessTime() - waitFrom;
	s_perf.words += (uint64_t)( s_cmd - s_dcb[s_back] );
	s_frame++;
	s_frameNo = s_frame;
	if ( s_frame % 64 == 0 ) TexCount();
	s_back ^= 1;
	s_fbIdx = ( s_fbIdx + 1 ) % 3;
	ApplySupersampling();
	BeginFrameCommands();
}

// =====================================================================
// Объекты GL
// =====================================================================
static GLuint s_nextName = 1;
static GLuint NewName() { return s_nextName++; }

// ---- буферы: данные — в видеопамяти. Кадр выполняется целиком при показе,
// поэтому если буфер уже нужен рисованию этого кадра, а программа его меняет —
// берём новую память (копию), старую освобождаем после показа.
struct Buffer { void *data; size_t size; int usedFrame, lateFrame; };	// lateFrame — RoStation: кадр, в котором данные меняет видеокарта
static Buffer s_buffers[65536];
static Buffer *FindBuffer( GLuint name ) { return name && name < 65536 ? &s_buffers[name] : NULL; }

// RoStation: видеопамять не кэшируется, обычное чтение из неё — порядка 100 МБ/с. movntdqa читает строками по 64 байта.
__attribute__(( target( "sse4.1" ) )) static void CopyFromVideo( void *to, const void *from, size_t n )
{
	_mm_mfence();								// свои записи могли ещё не дойти до памяти
	__m128i *d = (__m128i *)to, *s = (__m128i *)from;		// обе области выровнены на 256
	for ( ; n >= 64; n -= 64, d += 4, s += 4 )
	{
		const __m128i a = _mm_stream_load_si128( s ), b = _mm_stream_load_si128( s + 1 ), c = _mm_stream_load_si128( s + 2 ), e = _mm_stream_load_si128( s + 3 );
		_mm_stream_si128( d, a ); _mm_stream_si128( d + 1, b ); _mm_stream_si128( d + 2, c ); _mm_stream_si128( d + 3, e );
	}
	_mm_sfence();
	memcpy( d, s, n );
}
// то же для любых адресов
static void ReadVideo( uint8_t *to, const uint8_t *from, size_t n )
{
	alignas( 16 ) uint8_t part[4096];
	while ( n )
	{
		const size_t skip = (uintptr_t)from & 15, take = n < sizeof( part ) - skip ? n : sizeof( part ) - skip;
		CopyFromVideo( part, from - skip, ( skip + take + 63 ) & ~(size_t)63 );	// память выделена кусками по 256
		memcpy( to, part + skip, take );
		to += take; from += take; n -= take;
	}
}
static void BufferRealloc( Buffer *b, size_t size, bool keepData )
{
	void *nd = GpuAlloc( size ? size : 4, 256 );
	if ( keepData && b->data && nd ) { const size_t n = size < b->size ? size : b->size; CopyFromVideo( nd, b->data, n ); s_perf.copied += n; s_perf.copies++; }
	if ( b->data ) GpuFreeLater( b->data, b->size );
	b->data = nd;
	b->size = size;
	b->usedFrame = -1;
	b->lateFrame = -10;
}

static GLuint s_boundBuffer[8];
struct UniformRange { GLuint buffer; size_t offset, size; };		// size 0 — до конца буфера
static UniformRange s_uniformBuffers[64];
static bool BufferTargetOk( GLenum target )
{
	switch ( target )
	{
	case GL_ARRAY_BUFFER: case GL_ELEMENT_ARRAY_BUFFER: case 0x88EB: case 0x88EC:
	case 0x8F36: case 0x8F37: case 0x8A11: case 0x8C8E: return true;
	}
	return false;
}
static int BufferSlot( GLenum target )
{
	switch ( target )
	{
	case GL_ARRAY_BUFFER: return 0;
	case GL_ELEMENT_ARRAY_BUFFER: return 1;
	case 0x88EB: return 2;		// PIXEL_PACK
	case 0x88EC: return 3;		// PIXEL_UNPACK
	case 0x8F36: return 4;		// COPY_READ
	case 0x8F37: return 5;		// COPY_WRITE
	case 0x8A11: return 6;		// UNIFORM
	default: return 7;
	}
}

static GLuint s_drawFbo, s_readFbo;
static bool s_fbChanged = true;	// цель сменилась: перед следующим рисованием сбросить кэши (то, что
								// нарисовали в прошлую цель, иначе читается как текстура наполовину старым —
								// рваные полосы bloom: уменьшенная картинка из кэша цвета не дошла до памяти)
static GLfloat s_clearColor[4];
static GLint s_viewport[4] = { 0, 0, SCREEN_W, SCREEN_H };
static GLboolean s_enabled[64];
static int CapSlot( GLenum cap ) { return (int)( cap & 63 ); }

// =====================================================================
// Шейдеры и программы: .sb из tools/shadersbC.py (разбор как в tools/sbformat.py)
// =====================================================================
struct UniformElem { std::string name; int off; int size; int count; int glType = 0; };
struct SamplerDecl { std::string name; int index; int glType = 0; int binding = 0; };	// binding — место в таблице ресурсов
struct Shader
{
	GLenum type = 0;
	bool valid = false;
	void *code = NULL;			// машинный код в видеопамяти (адрес кратен 256)
	size_t codeBytes = 0;
	uint32_t crc = 0;			// FNV-1a кода (tools: найти файл .sb по отпечатку)
	uint32_t hdr[64] = {};		// заголовок Shdr: [4] RSRC1, [5] RSRC2, VS [6] VS_OUT_CONFIG, PS [7] COL_FORMAT…
	int hdrDw = 0;
	std::vector<uint32_t> slots;	// {тип, номер в API, регистр (>=16 — расширенная таблица), доп.}
	int cbSize = 0, cbBinding = 0;
	std::vector<UniformElem> elems;
	std::vector<SamplerDecl> samplers;
	std::vector<RsBlock> blocks;	// блоки констант (glBindBufferRange)
	std::vector<std::string> ins, outs;	// у VS outs — без gl_Position
	// RoStation: шейдер собран из текста прямо на консоли (glCompileShader)
	std::string source, log;
	std::vector<int> inLocs;		// номер массива вершин для входа k
	int tableReg = -1;				// SGPR с младшей половиной адреса таблицы ресурсов
};
static std::map<GLuint, Shader *> s_shaders;

struct ProgUniform { std::string name; int vsOff, psOff, size; int sampler; int glType = 0, count = 1; int samplerVs = -1; };	// sampler >= 0 — номер текстуры PS
struct Program
{
	GLuint vs = 0, ps = 0;
	bool linked = false;
	std::map<std::string, GLuint> attribLoc;	// glBindAttribLocation
	int vsAttribLoc[16];						// вход VS k -> номер массива вершин
	int nAttribs = 0;
	int psInputParam[32];						// вход PS k -> параметр VS
	int nPsInputs = 0;
	std::vector<ProgUniform> uniforms;
	std::vector<uint8_t> vsCB, psCB;			// «тень» буферов констант (копируется в кадр при рисовании)
	int samplerUnit[16], samplerUnitVs[16];
	struct Block { std::string name; int size, slot; bool inVs, inPs; };
	std::vector<Block> blocks;					// slot — точка привязки из glUniformBlockBinding
};
static std::map<GLuint, Program *> s_programs;
static GLuint s_curProgram;

static inline uint32_t RdU32( const uint8_t *p ) { uint32_t v; memcpy( &v, p, 4 ); return v; }
static std::string RdStr( const uint8_t *p, const uint8_t *end )
{
	const uint8_t *e = p;
	while ( e < end && *e ) e++;
	return std::string( (const char *)p, e - p );
}

// Разобрать блок glShaderBinary (формат 0): u32 0xE891BC71, 100, 1, len(src), src, u32 len(prog), 0xBEEF0400, prog
static bool ParseSb( Shader *sh, const uint8_t *b, size_t n )
{
	size_t at = 0;
	while ( at + 4 <= n && RdU32( b + at ) != 0xE891BC71u ) at += 4;
	if ( at + 16 > n ) return false;
	b += at; n -= at;
	uint32_t srcLen = RdU32( b + 12 );
	if ( 24 + srcLen > n || RdU32( b + 20 + srcLen ) != 0xBEEF0400u ) return false;
	const uint8_t *prog = b + 24 + srcLen;
	size_t progLen = RdU32( b + 16 + srcLen );
	// в поле длины засчитан и 4-байтный тег 0xBEEF0400 — программа на 4 байта короче
	// (tools/sbformat.py режет срезом и этого не замечает); берём, сколько есть
	if ( 24 + srcLen + progLen > n ) progLen = n - ( 24 + srcLen );
	const uint8_t *progEnd = prog + progLen;
	uint32_t gsize = RdU32( prog + 12 );
	const uint8_t *g = prog + 32;
	if ( memcmp( g, "Shdr", 4 ) ) return false;
	int hdrDw = g[9];
	if ( hdrDw > 64 ) return false;
	sh->hdrDw = hdrDw;
	for ( int i = 0; i < hdrDw; i++ ) sh->hdr[i] = RdU32( g + 16 + i * 4 );
	size_t codeAt = 16 + hdrDw * 4;
	size_t shaderSize = sh->hdr[0] & 0x7FFFFF;
	size_t infoAt = codeAt + shaderSize - 28;
	if ( infoAt + 28 > gsize || memcmp( g + infoAt, "OrbShdr", 7 ) ) return false;
	size_t length = RdU32( g + infoAt + 8 ) >> 8;
	int chunkBase = g[infoAt + 12], nslots = g[infoAt + 13];
	size_t slotsAt = infoAt - ( chunkBase + nslots ) * 4;
	sh->slots.clear();
	for ( int i = 0; i < nslots; i++ ) sh->slots.push_back( RdU32( g + slotsAt + i * 4 ) );
	// код без первой инструкции (s_mov_b32 vcc_hi, K)
	sh->codeBytes = length - 8;
	sh->code = GpuAlloc( sh->codeBytes + 256, 256 );
	if ( !sh->code ) return false;
	memcpy( sh->code, g + codeAt + 8, sh->codeBytes );
	{
		uint32_t h = 2166136261u;
		const uint8_t *c = g + codeAt + 8;
		for ( size_t i = 0; i < sh->codeBytes; i++ ) { h ^= c[i]; h *= 16777619u; }
		sh->crc = h;
	}
	// описание: буферы, константы, элементы, входы, выходы
	const uint8_t *m = g + gsize;
	uint32_t nbuf = RdU32( m ), ncon = RdU32( m + 4 ), nel = RdU32( m + 8 );
	int nin = m[16], nout = m[17];
	size_t o = 28;
	for ( uint32_t i = 0; i < nbuf; i++, o += 24 )
	{
		std::string name = RdStr( m + o + 20 + RdU32( m + o + 20 ), progEnd );
		if ( name == "__GLOBAL_CB__" ) sh->cbSize = (int)RdU32( m + o + 4 );
		else sh->samplers.push_back( { name, (int)RdU32( m + o ) } );
	}
	o += ncon * 32;
	for ( uint32_t i = 0; i < nel; i++, o += 36 )
	{
		UniformElem e;
		e.name = RdStr( m + o + 28 + RdU32( m + o + 28 ), progEnd );
		e.off = (int)RdU32( m + o + 4 );
		e.size = (int)RdU32( m + o + 8 );
		e.count = (int)RdU32( m + o + 12 );
		sh->elems.push_back( e );
	}
	for ( int i = 0; i < nin; i++, o += 16 ) sh->ins.push_back( RdStr( m + o + 8 + RdU32( m + o + 8 ), progEnd ) );
	for ( int i = 0; i < nout; i++, o += 16 )
	{
		std::string name = RdStr( m + o + 8 + RdU32( m + o + 8 ), progEnd );
		if ( name != "gl_Position" && name != "gl_FragColor" ) sh->outs.push_back( name );
	}
	return true;
}

static void ShaderFree( Shader *sh )
{
	if ( sh && sh->code ) GpuFreeLater( sh->code, sh->codeBytes + 256 );
	delete sh;
}

static bool LinkProgram( GLuint id, Program *p )
{
	p->linked = false;
	p->uniforms.clear();
	p->blocks.clear();
	Shader *vs = s_shaders.count( p->vs ) ? s_shaders[p->vs] : NULL;
	Shader *ps = s_shaders.count( p->ps ) ? s_shaders[p->ps] : NULL;
	if ( !vs || !ps || !vs->valid || !ps->valid ) return false;
	// атрибуты: вход VS k (по имени) -> номер массива вершин из glBindAttribLocation
	p->nAttribs = (int)vs->ins.size();
	if ( p->nAttribs > 16 ) return false;
	for ( int k = 0; k < p->nAttribs; k++ )
	{
		auto it = p->attribLoc.find( vs->ins[k] );
		p->vsAttribLoc[k] = it != p->attribLoc.end() ? (int)it->second : k < (int)vs->inLocs.size() ? vs->inLocs[k] : k;
	}
	// входы PS -> параметры VS по именам
	p->nPsInputs = (int)ps->ins.size();
	for ( int k = 0; k < p->nPsInputs && k < 32; k++ )
	{
		p->psInputParam[k] = -1;
		for ( size_t j = 0; j < vs->outs.size(); j++ )
			if ( vs->outs[j] == ps->ins[k] ) { p->psInputParam[k] = (int)j; break; }
		if ( p->psInputParam[k] < 0 )
		{
			static int s_said;
			if ( s_said++ < 10 ) ps4glLog( "ps4gl: program %u: pixel shader input \"%s\" is missing in the vertex shader", id, ps->ins[k].c_str() );
			p->psInputParam[k] = 0;
		}
	}
	// uniform: общий список по именам, у каждого — место в константах VS и/или PS
	auto add = [&]( const UniformElem &e, bool isVs ) {
		for ( auto &u : p->uniforms )
			if ( u.name == e.name ) { ( isVs ? u.vsOff : u.psOff ) = e.off; if ( e.size > u.size ) u.size = e.size; return; }
		ProgUniform u = { e.name, isVs ? e.off : -1, isVs ? -1 : e.off, e.size, -1, e.glType, e.count > 0 ? e.count : 1 };
		p->uniforms.push_back( u );
	};
	for ( auto &e : vs->elems ) add( e, true );
	for ( auto &e : ps->elems ) add( e, false );
	for ( auto &sd : ps->samplers )
	{
		ProgUniform u = { sd.name, -1, -1, 0, sd.index, sd.glType, 1 };
		p->uniforms.push_back( u );
	}
	for ( const Shader *one : { vs, ps } )
		for ( auto &b : one->blocks )
		{
			Program::Block *at = NULL;
			for ( auto &k : p->blocks ) if ( k.name == b.name ) at = &k;
			if ( !at ) { p->blocks.push_back( { b.name, b.size, 0, false, false } ); at = &p->blocks.back(); }
			if ( b.size > at->size ) at->size = b.size;
			( one == vs ? at->inVs : at->inPs ) = true;
		}
	for ( auto &sd : vs->samplers )
	{
		bool shared = false;
		for ( auto &u : p->uniforms ) if ( u.name == sd.name ) { u.samplerVs = sd.index; shared = true; }
		if ( !shared ) p->uniforms.push_back( { sd.name, -1, -1, 0, -1, sd.glType, 1, sd.index } );
	}
	p->vsCB.assign( vs->cbSize > 0 ? vs->cbSize : 16, 0 );
	p->psCB.assign( ps->cbSize > 0 ? ps->cbSize : 16, 0 );
	// до первого glUniform1i все сэмплеры читают слот 0; готовые шейдеры PS4GL — каждый свой
	for ( int i = 0; i < 16; i++ ) p->samplerUnit[i] = p->samplerUnitVs[i] = ps->tableReg < 0 ? i : 0;
	p->linked = true;
	return true;
}

static Program *CurProgram() { return s_programs.count( s_curProgram ) ? s_programs[s_curProgram] : NULL; }

// запись значения uniform: location = номер_в_списке * 1024 + индекс_в_массиве
static void UniformWrite( GLint loc, const void *data, size_t bytes, bool scalarInt, GLint ival )
{
	Program *p = CurProgram();
	if ( !p ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( loc < 0 ) return;				// -1 по правилам GL молча пропускается
	size_t i = (size_t)loc >> 10, idx = (size_t)loc & 1023;
	if ( i >= p->uniforms.size() ) { GlError( GL_INVALID_OPERATION ); return; }
	ProgUniform &u = p->uniforms[i];
	if ( u.sampler >= 0 || u.samplerVs >= 0 )
	{
		if ( scalarInt && u.sampler >= 0 && u.sampler < 16 ) p->samplerUnit[u.sampler] = ival;
		if ( scalarInt && u.samplerVs >= 0 && u.samplerVs < 16 ) p->samplerUnitVs[u.samplerVs] = ival;
		return;
	}
	auto put = [&]( std::vector<uint8_t> &cb, int off ) {
		if ( off < 0 ) return;
		size_t at = (size_t)off + idx * 16, lim = (size_t)off + (size_t)u.size;
		if ( at >= lim || at >= cb.size() ) return;
		size_t n = bytes;
		if ( at + n > lim ) n = lim - at;
		if ( at + n > cb.size() ) n = cb.size() - at;
		memcpy( &cb[at], data, n );
	};
	put( p->vsCB, u.vsOff );
	put( p->psCB, u.psOff );
}

// =====================================================================
// Текстуры, FBO, состояние, рисование, перенос кадра
// =====================================================================
static inline uint32_t F2U( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
// «тень» регистров контекста (0xA000..0xA3FF): каждая смена контекстного регистра
// заставляет видеокарту заводить новый контекст (их 8) и ждать старые рисования —
// поэтому пишем только то, что изменилось. Сбрасывается в начале кадра
// (InitDefaultHardwareState всё переставляет).
static void SetRegs( uint32_t op, uint32_t base, uint32_t reg, const uint32_t *v, uint32_t n )
{
	if ( op == 0x69 && reg >= 0xA000 && reg + n <= 0xA400 )
	{
		uint32_t r0 = reg - 0xA000, i = 0;
		while ( i < n && s_ctxValid[r0 + i] && s_ctxShadow[r0 + i] == v[i] ) i++;
		if ( i == n ) return;										// всё уже так
		for ( uint32_t k = 0; k < n; k++ ) { s_ctxShadow[r0 + k] = v[k]; s_ctxValid[r0 + k] = 1; }
	}
	*s_cmd++ = Pkt3( op, n + 1 );
	*s_cmd++ = reg - base;
	for ( uint32_t i = 0; i < n; i++ ) *s_cmd++ = v[i];
}
static void Ctx( uint32_t reg, uint32_t v ) { SetRegs( 0x69, 0xA000, reg, &v, 1 ); }
static void Uc( uint32_t reg, uint32_t v ) { SetRegs( 0x79, 0xC000, reg, &v, 1 ); }

// сбросить кэши цвета/глубины в память и сбросить кэш текстур (перед очисткой DMA,
// перед чтением цели рендера как текстуры и перед показом)
static void FlushCaches()
{
	*s_cmd++ = Pkt3( 0x46, 1 ); *s_cmd++ = 0x16;			// EVENT_WRITE: CACHE_FLUSH_AND_INV_EVENT
	*s_cmd++ = Pkt3( 0x43, 4 );								// SURFACE_SYNC
	*s_cmd++ = ( 1u << 25 ) | ( 1u << 26 ) | ( 1u << 23 ) | ( 1u << 22 ) | ( 1u << 6 ) | ( 1u << 27 ) | ( 1u << 29 );	// CB, DB, TC, TCL1; RoStation: и кэши констант и кода: их память используется снова
	*s_cmd++ = 0xFFFFFFFFu; *s_cmd++ = 0; *s_cmd++ = 10;
}

// Одна отправка — не больше 4 МБ команд (поле длины 20 бит): длинный кадр уходит частями.
static void ContinueFrame()
{
	// продолжение кадра — новая отправка: состояние видеокарты задаём заново, как в начале кадра
	s_cmdStart = s_cmd;
	s_cmd += sceGnmDrawInitDefaultHardwareState350( s_cmd, 256 );
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );
	s_fbChanged = true;
}
static void SubmitPart()
{
	if ( s_cmd == s_cmdStart ) return;
	FlushCaches();
	__sync_synchronize();
	void *addrs[1] = { s_cmdStart };
	uint32_t sizes[1] = { (uint32_t)( ( s_cmd - s_cmdStart ) * 4 ) };
	const int rs = s_noGpu ? 0 : sceGnmSubmitCommandBuffers( 1, addrs, sizes, NULL, NULL );
	static int s_said;
	if ( rs != 0 && s_said++ < 5 ) ps4glLog( "ps4gl: submitting a part of a frame failed: %x", rs );
	ContinueFrame();
}
static bool CmdRoom( size_t dwords )
{
	if ( (size_t)( s_cmd - s_cmdStart ) + dwords > ( 3u << 20 ) / 4 ) SubmitPart();
	if ( (size_t)( s_cmd - s_dcb[s_back] ) + dwords + 1024 < DCB_BYTES / 4 ) return true;
	static int s_said;
	if ( s_said++ < 5 ) ps4glLog( "ps4gl: command buffer is full, draw skipped" );
	GlError( GL_OUT_OF_MEMORY );
	return false;
}

// Отправить всё нарисованное видеокарте и дождаться конца работы, не показывая кадр.
// Обычно команды копятся до ps4glSwapBuffers, но процессору иногда нужен готовый результат.
// Ограждения glFenceSync: номер по порядку и кадр, в котором поставлено.
static uint64_t s_fenceLast, s_fenceDone;
static volatile uint32_t *s_waitLabel;
static uint32_t s_waitValue;
static bool SubmitAndWait()
{
	if ( !s_waitLabel )
	{
		s_waitLabel = (volatile uint32_t *)GpuAlloc( 256, 256 );
		if ( !s_waitLabel ) return false;
		*s_waitLabel = 0;
	}
	const uint32_t value = ++s_waitValue;
	FlushCaches();
	uint64_t a = (uint64_t)(uintptr_t)s_waitLabel;
	*s_cmd++ = Pkt3( 0x47, 5 );									// EVENT_WRITE_EOP: метка после всей работы
	*s_cmd++ = 0x28u | ( 5u << 8 );								// BOTTOM_OF_PIPE_TS
	*s_cmd++ = (uint32_t)a;
	*s_cmd++ = (uint32_t)( a >> 32 & 0xFFFF ) | ( 1u << 29 );	// DATA_SEL = 32 бита
	*s_cmd++ = value;
	*s_cmd++ = 0;
	__sync_synchronize();
	void *addrs[1] = { s_cmdStart };
	uint32_t sizes[1] = { (uint32_t)( ( s_cmd - s_cmdStart ) * 4 ) };
	int rs = s_noGpu ? 0 : sceGnmSubmitCommandBuffers( 1, addrs, sizes, NULL, NULL );
	if ( s_noGpu ) *s_waitLabel = value;
	if ( rs != 0 )
	{
		ps4glLog( "ps4gl: submit before reading failed: %x", rs );
		return false;
	}
	ContinueFrame();
	for ( int waited = 0; *s_waitLabel != value; waited++ )
	{
		if ( waited > 20000 )									// больше двух секунд: видеокарта зависла
		{
			ps4glLog( "ps4gl: GPU did not finish in time" );
			return false;
		}
		sceKernelUsleep( 100 );
	}
	s_fenceDone = s_fenceLast;									// всё, что было до этого места, выполнено
	return true;
}

// ---- данные рисований на кадр (константы, таблицы V#, вершины переноса) ----
static uint8_t *s_upload[2];
static const size_t UPLOAD_BYTES = 48u << 20;
static size_t s_uploadOff;
static void *Upload( const void *src, size_t bytes, size_t align = 256 )
{
	size_t o = ( s_uploadOff + align - 1 ) & ~( align - 1 );
	if ( o + bytes > UPLOAD_BYTES )
	{
		static int s_said;
		if ( s_said++ < 5 ) ps4glLog( "ps4gl: per-frame upload memory is full" );
		GlError( GL_OUT_OF_MEMORY );
		return NULL;
	}
	s_uploadOff = o + bytes;
	uint8_t *p = s_upload[s_back] + o;
	if ( src ) memcpy( p, src, bytes );
	return p;
}

// ---- текстуры: раскладка «линейная» (индекс 8) ----
// RoStation: четыре вида текстур OpenGL ES 3. Уровни лежат подряд, в уровне подряд слои (грани
// куба, слои массива, срезы 3D) — «линейная выровненная» раскладка GFX7: шаг строки кратен
// 64 байтам, слой кратен 256 байтам, у текстур с уровнями стороны дополнены до степени двойки
// (POW2_PAD). Правила те же, что в AddrLib из Mesa и в shadPS4 (ComputeImageSize).
enum { TEX_2D, TEX_CUBE, TEX_3D, TEX_ARRAY, TEX_KINDS };
struct Texture
{
	int kind = TEX_2D, layers = 1, deep = 1;	// слои (6 у куба) и глубина 3D
	int w = 0, h = 0, pitch = 0, rows = 0;	// pitch и rows — в элементах (у BC — в блоках)
	int bpe = 4, block = 1;					// байт на элемент, размер блока (4 у BC)
	uint32_t dfmt = 10, nfmt = 0, sel = 0;	// формат T#, перестановка каналов
	bool bgra = false, depth = false;
	int cbFormat = 0xA, cbNumber = 0;		// формат как цели рендера (CB)
	void *mem = NULL;
	size_t bytes = 0;
	GLenum wrapS = 0x2901, wrapT = 0x2901, wrapR = 0x2901, minF = 0x2702, magF = 0x2601;
	GLenum compare = 0, compareFunc = 0x0203;	// GL_COMPARE_REF_TO_TEXTURE, GL_LEQUAL
	int baseLevel = 0, maxLevel = 1000, aniso = 1;
	float minLod = -1000, maxLod = 1000;
	bool fixedSize = false;					// glTexStorage*
	bool pow2 = false;						// уровни дополнены до степени двойки
	int levels = 1;
	int usedFrame = -10;					// RoStation: последний кадр, команды которого трогают текстуру
	uint32_t filled = 1;					// какие уровни уже загружены
	size_t mipOff[16] = {}, mipSlice[16] = {};	// начало уровня и размер одного слоя, байт
	int mipPitch[16] = {}, mipW[16] = {}, mipH[16] = {}, mipD[16] = {};
	size_t At( int level, int slice ) const { return mipOff[level] + (size_t)slice * mipSlice[level]; }
	int Slices( int level ) const { return kind == TEX_3D ? mipD[level] : layers; }
};
static std::map<GLuint, Texture *> s_textures;
static GLuint s_activeUnit;
static GLuint s_bound[TEX_KINDS][32];		// у каждого вида текстур своя привязка в каждом слоте
struct SamplerObj { GLenum wrapS = 0x2901, wrapT = 0x2901, wrapR = 0x2901, minF = 0x2702, magF = 0x2601, compare = 0, compareFunc = 0x0203; int aniso = 1; float minLod = -1000, maxLod = 1000; };
static std::map<GLuint, SamplerObj> s_samplers;
static GLuint s_boundSampler[32];
static GLint s_unpackAlign = 4, s_unpackRow, s_unpackImage, s_skipPixels, s_skipRows, s_skipImages;

static const uint32_t SEL_RGBA = 4u | ( 5u << 3 ) | ( 6u << 6 ) | ( 7u << 9 );
static const uint32_t SEL_BGRA = 6u | ( 5u << 3 ) | ( 4u << 6 ) | ( 7u << 9 );

static Texture *TexOf( GLuint t ) { auto it = s_textures.find( t ); return it == s_textures.end() ? NULL : it->second; }

static int NextPow2( int v ) { int p = 1; while ( p < v ) p <<= 1; return p; }
static int FullChain( int w, int h, int d ) { int m = w > h ? w : h, n = 1; if ( d > m ) m = d; while ( m > 1 ) { m >>= 1; n++; } return n > 14 ? 14 : n; }
// Выделить память. wanted — сколько уровней: 0 — по обстоятельствам (вся цепочка у степеней двойки:
// изменяемая текстура не говорит заранее, будут ли у неё уровни; у остальных она вырастет в TexGrow).
static bool TexAlloc( Texture *t, int w, int h, int layers = 1, int deep = 1, int wanted = 0 )
{
	const bool isPow2 = !( w & ( w - 1 ) ) && !( h & ( h - 1 ) ) && !( deep & ( deep - 1 ) );
	const int full = FullChain( w, h, deep );
	int levels = wanted ? ( wanted < full ? wanted : full ) : isPow2 && !t->depth && w >= 4 && h >= 4 ? full : 1;
	if ( t->depth ) levels = 1;					// у глубины свои плитки: уровни не поддержаны
	const bool pad = levels > 1;
	const int pitch0 = ( ( pad ? NextPow2( w ) : w ) + 63 ) & ~63;		// кратно 64: так требует цель рендера
	size_t mipOff[16] = {}, mipSlice[16] = {}, off = 0;
	int mipPitch[16] = {}, mipW[16] = {}, mipH[16] = {}, mipD[16] = {};
	const int pitchStep = 64 / t->bpe > 8 ? 64 / t->bpe : 8;
	for ( int l = 0; l < levels; l++ )
	{
		mipW[l] = w >> l ? w >> l : 1; mipH[l] = h >> l ? h >> l : 1; mipD[l] = deep >> l ? deep >> l : 1;
		int p = pitch0 >> l ? pitch0 >> l : 1, r = mipH[l], d = mipD[l];
		if ( pad ) { p = NextPow2( p ); r = NextPow2( ( h >> l ) ? ( h >> l ) : 1 ); d = NextPow2( d ); }
		if ( pad && l == 0 ) r = NextPow2( h );
		p = ( p + pitchStep - 1 ) / pitchStep * pitchStep;
		if ( t->depth ) r = ( r + 7 ) & ~7;
		while ( (size_t)p * r * t->bpe % 256 ) p += pitchStep;
		mipPitch[l] = p; mipSlice[l] = (size_t)p * r * t->bpe; mipOff[l] = off;
		off += mipSlice[l] * ( t->kind == TEX_3D ? d : pad ? NextPow2( layers ) : layers );	// видеокарта считает и слои степенью двойки
	}
	// запас по 8 строк: цель рендера считает строки восьмёрками
	size_t bytes = off + (size_t)mipPitch[0] * 8 * t->bpe;
	bool same = t->mem && t->bytes == bytes && t->w == w && t->h == h && t->levels == levels && t->layers == layers && t->deep == deep;
	if ( !same )
	{
		if ( t->mem ) GpuFreeLater( t->mem, t->bytes );
		t->mem = GpuAlloc( bytes, bytes >= 0x10000 ? 0x10000 : 0x1000 );
		t->bytes = bytes;
		if ( t->mem ) memset( t->mem, 0, bytes );
		t->filled = 1;
		t->usedFrame = -10;
	}
	t->w = w; t->h = h; t->pitch = mipPitch[0]; t->rows = ( h + 7 ) & ~7; t->levels = levels; t->layers = layers; t->deep = deep; t->pow2 = pad;
	memcpy( t->mipOff, mipOff, sizeof( mipOff ) ); memcpy( t->mipPitch, mipPitch, sizeof( mipPitch ) ); memcpy( t->mipSlice, mipSlice, sizeof( mipSlice ) );
	memcpy( t->mipW, mipW, sizeof( mipW ) ); memcpy( t->mipH, mipH, sizeof( mipH ) ); memcpy( t->mipD, mipD, sizeof( mipD ) );
	return t->mem != NULL;
}
// сколько уровней подряд от 0 загружено (минус один) — это LAST_LEVEL у T#
static int TexLastLevel( const Texture *t )
{
	int last = 0;
	while ( last + 1 < t->levels && last + 1 <= t->maxLevel && ( t->filled >> ( last + 1 ) & 1 ) ) last++;
	return last;
}
// Один слой одного уровня как обычная плоская текстура: цель рендера или источник переноса.
static Texture LevelView( const Texture *t, int level, int slice )
{
	Texture v = *t;
	if ( level < 0 || level >= t->levels || slice < 0 || slice >= t->Slices( level ) || !t->mem ) { v.mem = NULL; return v; }
	v.kind = TEX_2D; v.layers = v.deep = v.levels = 1; v.filled = 1; v.pow2 = false;
	v.mem = (uint8_t *)t->mem + t->At( level, slice );
	v.w = t->mipW[level]; v.h = t->mipH[level]; v.pitch = t->mipPitch[level]; v.rows = ( v.h + 7 ) & ~7;
	v.mipOff[0] = 0; v.mipSlice[0] = t->mipSlice[level]; v.mipPitch[0] = v.pitch; v.mipW[0] = v.w; v.mipH[0] = v.h; v.mipD[0] = 1;
	return v;
}

static int FmtComps( GLenum fmt )
{
	switch ( fmt )
	{
	case GL_ALPHA: case GL_LUMINANCE: case 0x1903: case 0x1902: return 1;		// RED, DEPTH
	case GL_LUMINANCE_ALPHA: case 0x8227: case 0x84F9: return 2;				// RG, DEPTH_STENCIL
	case GL_RGB: case 0x80E0: return 3;
	}
	return 4;
}
static int TypeBytes( GLenum type )
{
	switch ( type )
	{
	case GL_UNSIGNED_BYTE: case GL_BYTE: return 1;
	case GL_UNSIGNED_SHORT: case GL_SHORT: case 0x140B: case 0x8D61: return 2;
	}
	return 4;
}
// пиксель целиком в одном слове: 2 или 4 байта, 0 — каналы лежат отдельно
static int PackedBytes( GLenum type )
{
	switch ( type )
	{
	case 0x8033: case 0x8034: case 0x8363: case 0x8365: case 0x8366: return 2;
	case 0x84FA: case 0x8367: case 0x8368: case 0x8C3B: case 0x8C3E: return 4;
	}
	return 0;
}
// Форматы OpenGL ES 3 с заданной точностью. false — формат без размера или незнакомый.
static bool TexSizedFormat( Texture *t, GLenum f )
{
	const uint32_t R = 4u | ( 1u << 9 ), RG = 4u | ( 5u << 3 ) | ( 1u << 9 ), RGB = 4u | ( 5u << 3 ) | ( 6u << 6 ) | ( 1u << 9 ), A = SEL_RGBA;
	struct Row { GLenum f; uint8_t bpe, dfmt, nfmt, cb, cbn; uint32_t sel; } const rows[] = {
		{ 0x8229, 1, 1, 0, 1, 0, R }, { 0x822B, 2, 3, 0, 3, 0, RG }, { 0x8051, 4, 10, 0, 10, 0, RGB }, { 0x8058, 4, 10, 0, 10, 0, A },		// R8, RG8, RGB8, RGBA8
		{ 0x8F94, 1, 1, 1, 1, 1, R }, { 0x8F95, 2, 3, 1, 3, 1, RG }, { 0x8F97, 4, 10, 1, 10, 1, A },										// *_SNORM
		{ 0x8C41, 4, 10, 9, 10, 6, RGB }, { 0x8C43, 4, 10, 9, 10, 6, A },																	// SRGB8, SRGB8_ALPHA8
		{ 0x8D62, 4, 10, 0, 10, 0, RGB }, { 0x8056, 4, 10, 0, 10, 0, A }, { 0x8057, 4, 10, 0, 10, 0, A },									// RGB565, RGBA4, RGB5_A1 — как RGBA8
		{ 0x8059, 4, 9, 0, 9, 0, A }, { 0x8C3A, 4, 6, 7, 6, 7, RGB }, { 0x8C3D, 4, 34, 7, 0, 0, RGB },										// RGB10_A2, R11F_G11F_B10F, RGB9_E5
		{ 0x822D, 2, 2, 7, 2, 7, R }, { 0x822F, 4, 5, 7, 5, 7, RG }, { 0x881B, 8, 12, 7, 12, 7, RGB }, { 0x881A, 8, 12, 7, 12, 7, A },		// 16F
		{ 0x822E, 4, 4, 7, 4, 7, R }, { 0x8230, 8, 11, 7, 11, 7, RG }, { 0x8815, 16, 14, 7, 14, 7, RGB }, { 0x8814, 16, 14, 7, 14, 7, A },	// 32F
		{ 0x8232, 1, 1, 4, 1, 4, R }, { 0x8238, 2, 3, 4, 3, 4, RG }, { 0x8D7C, 4, 10, 4, 10, 4, A },										// 8UI
		{ 0x8234, 2, 2, 4, 2, 4, R }, { 0x823A, 4, 5, 4, 5, 4, RG }, { 0x8D76, 8, 12, 4, 12, 4, A },										// 16UI
		{ 0x8236, 4, 4, 4, 4, 4, R }, { 0x823C, 8, 11, 4, 11, 4, RG }, { 0x8D70, 16, 14, 4, 14, 4, A },									// 32UI
	};
	for ( const Row &r : rows ) if ( r.f == f )
	{
		t->block = 1; t->bgra = t->depth = false;
		t->bpe = r.bpe; t->dfmt = r.dfmt; t->nfmt = r.nfmt; t->cbFormat = r.cb; t->cbNumber = r.cbn; t->sel = r.sel;
		return true;
	}
	switch ( f )
	{
	case 0x81A5: case 0x81A6: case 0x81A7: case 0x8CAC: case 0x88F0: case 0x8CAD:	// DEPTH16/24/32/32F, DEPTH24_STENCIL8, DEPTH32F_STENCIL8
		t->block = 1; t->bpe = 4; t->bgra = false; t->depth = true; t->cbFormat = 0xA; t->cbNumber = 0;
		t->dfmt = 4; t->nfmt = 7; t->sel = R;
		return true;
	}
	return false;
}

// формат хранения по параметрам glTexImage2D
static void TexChooseFormat( Texture *t, GLenum ifmt, GLenum fmt, GLenum type )
{
	if ( ifmt == 0x1903 || ifmt == 0x8227 ) { if ( type == GL_UNSIGNED_BYTE ) ifmt = ifmt == 0x1903 ? 0x8229 : 0x822B; }	// RED, RG
	if ( TexSizedFormat( t, ifmt ) ) return;
	t->block = 1; t->bpe = 4; t->dfmt = 10; t->nfmt = 0; t->sel = SEL_RGBA; t->bgra = false; t->depth = false;
	t->cbFormat = 0xA; t->cbNumber = 0;
	bool srgb = ifmt == 0x8C43 || ifmt == 0x8C41 || ifmt == 0x8C47 || ifmt == 0x8C45;	// SRGB8_ALPHA8, SRGB8, SLUMINANCE8…
	if ( fmt == 0x1902 || fmt == 0x84F9 )					// DEPTH_COMPONENT, DEPTH_STENCIL
	{ t->depth = true; t->dfmt = 4; t->nfmt = 7; t->sel = 4u | ( 4u << 3 ) | ( 4u << 6 ) | ( 1u << 9 ); return; }
	if ( type == GL_UNSIGNED_SHORT && !( fmt == 0x1902 || fmt == 0x84F9 ) )
	{
		// 16 бит на канал без знака — формат 16_16_16_16 UNORM;
		// 3 компоненты храним как 4 (недостающие — нулями/единицей в ConvertRow)
		t->bpe = 8; t->dfmt = 12; t->nfmt = 0; t->cbFormat = 0xC; t->cbNumber = 0;
		int comps = FmtComps( fmt );
		if ( comps == 1 ) t->sel = 4u | ( 4u << 3 ) | ( 4u << 6 ) | ( 1u << 9 );
		else if ( comps == 2 ) t->sel = 4u | ( 4u << 3 ) | ( 4u << 6 ) | ( 5u << 9 );
		else if ( comps == 3 ) t->sel = 4u | ( 5u << 3 ) | ( 6u << 6 ) | ( 1u << 9 );
		return;
	}
	bool half = type == 0x140B || type == 0x8D61;
	if ( half || type == GL_FLOAT )
	{
		// 1..4 компоненты; 3 храним как 4 (у цели рендера 3-компонентных float нет)
		int comps = FmtComps( fmt );
		static const uint32_t dHalf[5] = { 0, 2, 5, 12, 12 }, dFloat[5] = { 0, 4, 11, 14, 14 };
		static const uint32_t cHalf[5] = { 0, 2, 5, 0xC, 0xC }, cFloat[5] = { 0, 4, 0xB, 0xE, 0xE };
		int store = comps == 3 ? 4 : comps;
		t->bpe = store * ( half ? 2 : 4 );
		t->dfmt = half ? dHalf[comps] : dFloat[comps];
		t->cbFormat = half ? cHalf[comps] : cFloat[comps];
		t->nfmt = 7; t->cbNumber = 7;
		if ( fmt == GL_LUMINANCE ) t->sel = 4u | ( 4u << 3 ) | ( 4u << 6 ) | ( 1u << 9 );
		else if ( fmt == GL_ALPHA ) t->sel = 0u | ( 0u << 3 ) | ( 0u << 6 ) | ( 4u << 9 );
		else if ( fmt == GL_LUMINANCE_ALPHA ) t->sel = 4u | ( 4u << 3 ) | ( 4u << 6 ) | ( 5u << 9 );
		else if ( comps == 1 ) t->sel = 4u | ( 0u << 3 ) | ( 0u << 6 ) | ( 1u << 9 );
		else if ( comps == 2 ) t->sel = 4u | ( 5u << 3 ) | ( 0u << 6 ) | ( 1u << 9 );
		else if ( comps == 3 ) t->sel = 4u | ( 5u << 3 ) | ( 6u << 6 ) | ( 1u << 9 );
		return;
	}
	if ( fmt == 0x80E1 && ( type == GL_UNSIGNED_BYTE || type == 0x8367 ) )	// BGRA, 8_8_8_8_REV
		t->bgra = true, t->sel = SEL_BGRA;
	if ( srgb ) t->nfmt = 9, t->cbNumber = 6;
}

static void TexChooseCompressed( Texture *t, GLenum ifmt )
{
	t->block = 4; t->sel = SEL_RGBA; t->bgra = false; t->depth = false; t->nfmt = 0;
	switch ( ifmt )
	{
	case 0x83F0: case 0x83F1: case 0x8C4C: case 0x8C4D: t->dfmt = 35; t->bpe = 8; break;	// DXT1 -> BC1
	case 0x83F2: case 0x8C4E: t->dfmt = 36; t->bpe = 16; break;							// DXT3 -> BC2
	default: t->dfmt = 37; t->bpe = 16; break;												// DXT5 -> BC3
	}
	if ( ifmt >= 0x8C4C && ifmt <= 0x8C4F ) t->nfmt = 9;
}

// одна строка исходных пикселей -> строка хранения (RGBA8 или как есть)
static void ConvertRow( const Texture *t, uint8_t *dst, const uint8_t *src, int w, GLenum fmt, GLenum type )
{
	if ( t->bpe != 4 || t->depth || t->nfmt == 7 || t->nfmt == 4 || t->dfmt != 10 )
	{
		const int packed = PackedBytes( type ), se = packed ? packed : FmtComps( fmt ) * TypeBytes( type );	// байт на пиксель в источнике
		if ( se == t->bpe ) { memcpy( dst, src, (size_t)w * se ); return; }
		int n = se < t->bpe ? se : t->bpe;
		for ( int x = 0; x < w; x++ ) { memcpy( dst + (size_t)x * t->bpe, src + (size_t)x * se, n ); if ( n < t->bpe ) memset( dst + (size_t)x * t->bpe + n, 0, t->bpe - n ); }
		return;
	}
	if ( type == GL_UNSIGNED_BYTE || type == 0x8367 )
	{
		switch ( fmt )
		{
		case GL_RGBA: case 0x80E1: memcpy( dst, src, (size_t)w * 4 ); return;
		case GL_RGB: for ( int x = 0; x < w; x++ ) { dst[4 * x] = src[3 * x]; dst[4 * x + 1] = src[3 * x + 1]; dst[4 * x + 2] = src[3 * x + 2]; dst[4 * x + 3] = 255; } return;
		case 0x80E0: for ( int x = 0; x < w; x++ ) { dst[4 * x] = src[3 * x + 2]; dst[4 * x + 1] = src[3 * x + 1]; dst[4 * x + 2] = src[3 * x]; dst[4 * x + 3] = 255; } return;	// BGR
		case GL_LUMINANCE: for ( int x = 0; x < w; x++ ) { dst[4 * x] = dst[4 * x + 1] = dst[4 * x + 2] = src[x]; dst[4 * x + 3] = 255; } return;
		case GL_ALPHA: for ( int x = 0; x < w; x++ ) { dst[4 * x] = dst[4 * x + 1] = dst[4 * x + 2] = 0; dst[4 * x + 3] = src[x]; } return;
		case GL_LUMINANCE_ALPHA: for ( int x = 0; x < w; x++ ) { dst[4 * x] = dst[4 * x + 1] = dst[4 * x + 2] = src[2 * x]; dst[4 * x + 3] = src[2 * x + 1]; } return;
		}
	}
	const uint16_t *s16 = (const uint16_t *)src;
	for ( int x = 0; x < w; x++ )
	{
		uint16_t v = s16[x];
		uint8_t r, g, b, a;
		if ( type == 0x8365 ) { a = ( v >> 12 ) * 17; r = ( ( v >> 8 ) & 15 ) * 17; g = ( ( v >> 4 ) & 15 ) * 17; b = ( v & 15 ) * 17; }		// 4_4_4_4_REV (A4R4G4B4)
		else if ( type == 0x8366 ) { a = ( v >> 15 ) ? 255 : 0; r = ( ( v >> 10 ) & 31 ) * 255 / 31; g = ( ( v >> 5 ) & 31 ) * 255 / 31; b = ( v & 31 ) * 255 / 31; }	// 1_5_5_5_REV
		else if ( type == 0x8033 ) { r = ( v >> 12 ) * 17; g = ( ( v >> 8 ) & 15 ) * 17; b = ( ( v >> 4 ) & 15 ) * 17; a = ( v & 15 ) * 17; }	// 4_4_4_4
		else if ( type == 0x8034 ) { r = ( v >> 11 ) * 255 / 31; g = ( ( v >> 6 ) & 31 ) * 255 / 31; b = ( ( v >> 1 ) & 31 ) * 255 / 31; a = v & 1 ? 255 : 0; }	// 5_5_5_1
		else { r = ( v >> 11 ) * 255 / 31; g = ( ( v >> 5 ) & 63 ) * 255 / 63; b = ( v & 31 ) * 255 / 31; a = 255; }						// 5_6_5
		dst[4 * x] = r; dst[4 * x + 1] = g; dst[4 * x + 2] = b; dst[4 * x + 3] = a;
	}
}

static int SrcBytesPerPixel( GLenum fmt, GLenum type, const Texture *t )
{
	const int packed = PackedBytes( type );
	return packed ? packed : FmtComps( fmt ) * TypeBytes( type );
}

// RoStation: команды кадра выполняются при показе. Чтобы изменить память, которая уже нужна рисованиям,
// новые данные кладутся в данные кадра, а на место их переносит видеокарта — в своём порядке среди команд.
static uint32_t *s_dmaEnd;
static int s_dmaFrame = -1;
static void DmaOpen()
{
	if ( s_cmd == s_dmaEnd && s_dmaFrame == s_frameNo ) return;		// после прошлого переноса ничего не рисовали
	*s_cmd++ = Pkt3( 0x46, 1 ); *s_cmd++ = 0x10u | ( 4u << 8 );		// PS_PARTIAL_FLUSH: прежние рисования дочитали память
	*s_cmd++ = Pkt3( 0x46, 1 ); *s_cmd++ = 0x0Fu | ( 4u << 8 );		// VS_PARTIAL_FLUSH
	FlushCaches();
	s_fbChanged = true;												// перед следующим рисованием сбросить кэши
}
static void DmaCopy( void *to, const void *from, size_t bytes )
{
	for ( size_t o = 0; o < bytes; )
	{
		const uint32_t n = (uint32_t)( bytes - o < 1024 * 1024 ? bytes - o : 1024 * 1024 );
		const uint64_t a = (uint64_t)(uintptr_t)from + o, b = (uint64_t)(uintptr_t)to + o;
		*s_cmd++ = 0xC0055000u; *s_cmd++ = 1u << 31;				// DMA_DATA: память -> память, CP_SYNC
		*s_cmd++ = (uint32_t)a; *s_cmd++ = (uint32_t)( a >> 32 );
		*s_cmd++ = (uint32_t)b; *s_cmd++ = (uint32_t)( b >> 32 );
		*s_cmd++ = n;
		o += n;
	}
	s_dmaEnd = s_cmd; s_dmaFrame = s_frameNo;
}
// место в данных кадра с тем же смещением от 32 байт, что и у цели; NULL — места нет
static uint8_t *DmaSource( const void *to, size_t bytes )
{
	uint8_t *p = s_uploadOff + bytes + 64 <= UPLOAD_BYTES / 2 && CmdRoom( 1024 ) ? (uint8_t *)Upload( NULL, bytes + 32, 32 ) : NULL;
	return p ? p + ( (uintptr_t)to & 31 ) : NULL;
}

static bool BufferBusy( const Buffer *b ) { return b->usedFrame >= 0 && b->usedFrame >= s_frameNo - 1; }
// процессор будет читать буфер: дождаться переносов, которые видеокарта ещё не сделала
static void BufferSync( Buffer *b )
{
	if ( b->lateFrame < s_frameNo - 1 ) return;
	if ( CmdRoom( 1024 ) ) SubmitAndWait();
	b->lateFrame = -10;
}
// перед прямой записью на CPU: если буфер уже в рисовании — работаем с копией
static void BufferBeforeWrite( Buffer *b )
{
	if ( !b->data || !BufferBusy( b ) ) return;
	BufferSync( b );
	BufferRealloc( b, b->size, true );
}
// записать часть буфера; границы проверены
static void BufferWrite( Buffer *b, size_t off, size_t size, const void *data )
{
	if ( !size ) return;
	if ( BufferBusy( b ) )
	{
		uint8_t *to = (uint8_t *)b->data + off, *p;
		if ( size == b->size ) BufferRealloc( b, size, false );
		else if ( ( p = DmaSource( to, size ) ) )
		{
			memcpy( p, data, size );
			DmaOpen();
			DmaCopy( to, p, size );
			b->usedFrame = b->lateFrame = s_frameNo;
			s_perf.late++;
			return;
		}
		else BufferBeforeWrite( b );
	}
	if ( b->data ) memcpy( (char *)b->data + off, data, size );
}
// буферы, которые программа открыла, пока они нужны рисованиям: она пишет в обычную память
struct Mapped { size_t off; std::vector<uint8_t> bytes; };
static std::map<Buffer *, Mapped> s_mapped;

static const uint8_t *UnpackSource( const void *pixels )
{
	if ( s_boundBuffer[3] )		// PIXEL_UNPACK_BUFFER: pixels — смещение в буфере
	{
		Buffer *b = FindBuffer( s_boundBuffer[3] );
		if ( b ) BufferSync( b );
		return b && b->data ? (const uint8_t *)b->data + (uintptr_t)pixels : NULL;
	}
	return (const uint8_t *)pixels;
}

// RoStation: запись строк в текстуру: прямо, а если текстура уже нужна этому или прошлому кадру — видеокартой.
struct TexWriter
{
	bool late;
	explicit TexWriter( const Texture *t ) : late( t->usedFrame >= s_frameNo - 1 ) {}
	uint8_t *Row( uint8_t *dst, size_t bytes )
	{
		if ( !late ) return dst;
		uint8_t *p = DmaSource( dst, bytes );
		if ( !p ) { late = false; SubmitAndWait(); return dst; }
		DmaOpen();
		DmaCopy( dst, p, bytes );
		return p;
	}
};

static void TexUpload( Texture *t, int x0, int y0, int w, int h, GLenum fmt, GLenum type, const void *pixels, int level = 0, int z0 = 0, int d = 1 )
{
	const uint8_t *src = UnpackSource( pixels );
	if ( !src || !t->mem || level < 0 || level >= t->levels ) return;
	if ( t->depth )
	{
		static int s_said;
		if ( s_said++ < 3 ) ps4glLog( "ps4gl: uploading a depth texture from memory is not supported" );
		return;
	}
	const int sbpp = SrcBytesPerPixel( fmt, type, t );
	const size_t srow = ( (size_t)( s_unpackRow ? s_unpackRow : w ) * sbpp + s_unpackAlign - 1 ) / s_unpackAlign * s_unpackAlign;
	const size_t simage = srow * ( s_unpackImage ? s_unpackImage : h );
	src += (size_t)s_skipPixels * sbpp + s_skipRows * srow + s_skipImages * simage;
	if ( x0 + w > t->mipW[level] ) w = t->mipW[level] - x0;
	if ( w <= 0 ) return;
	TexWriter out( t );
	for ( int z = 0; z < d && z0 + z < t->Slices( level ); z++ )
	{
		uint8_t *base = (uint8_t *)t->mem + t->At( level, z0 + z );
		for ( int y = 0; y < h && y0 + y < t->mipH[level]; y++ )
			ConvertRow( t, out.Row( base + ( (size_t)( y0 + y ) * t->mipPitch[level] + x0 ) * t->bpe, (size_t)w * t->bpe ), src + z * simage + y * srow, w, fmt, type );
	}
}

// вид текстуры и грань куба по target; -1 — такого нет
static int KindOf( GLenum target, int *face = NULL )
{
	if ( target >= 0x8515 && target <= 0x851A ) { if ( face ) *face = (int)( target - 0x8515 ); return TEX_CUBE; }
	switch ( target ) { case GL_TEXTURE_2D: return TEX_2D; case 0x8513: return TEX_CUBE; case 0x806F: return TEX_3D; case 0x8C1A: return TEX_ARRAY; }
	return -1;
}
// у текстуры по умолчанию (номер 0) памяти нет: в неё не пишем
static Texture *BoundTex( GLenum target )
{
	const int k = KindOf( target );
	return k < 0 ? NULL : TexOf( s_bound[k][s_activeUnit & 31] );
}
static int KindOfSampler( int glType )
{
	switch ( glType )
	{
	case 0x8B60: case 0x8DC5: case 0x8DCC: case 0x8DD4: return TEX_CUBE;
	case 0x8B5F: case 0x8DCB: case 0x8DD3: return TEX_3D;
	case 0x8DC1: case 0x8DC4: case 0x8DCF: case 0x8DD7: return TEX_ARRAY;
	}
	return TEX_2D;
}

static void TSharp( uint32_t *d, const Texture *t )
{
	static const uint32_t types[TEX_KINDS] = { 9, 11, 10, 13 };
	const int last = TexLastLevel( t ), base = t->baseLevel < last ? t->baseLevel : last;
	const uint32_t lastSlice = (uint32_t)( t->kind == TEX_3D ? t->deep : t->layers ) - 1;
	uint64_t a = (uint64_t)(uintptr_t)t->mem;
	d[0] = (uint32_t)( a >> 8 );
	d[1] = (uint32_t)( a >> 40 & 0xFF ) | ( t->dfmt << 20 ) | ( t->nfmt << 26 );
	d[2] = (uint32_t)( t->w - 1 ) | ( (uint32_t)( t->h - 1 ) << 14 );
	d[3] = t->sel | ( (uint32_t)base << 12 ) | ( (uint32_t)last << 16 ) | ( ( t->depth ? 5u : 8u ) << 20 ) | ( t->pow2 ? 1u << 25 : 0 ) | ( types[t->kind] << 28 );	// раскладка: 8 — линейная, 5 — плитки глубины
	d[4] = (uint32_t)( t->pitch * t->block - 1 ) << 13 | ( t->kind == TEX_3D || t->kind == TEX_ARRAY ? lastSlice : 0 );	// шаг строки в пикселях, DEPTH
	d[5] = t->kind == TEX_2D ? 0 : lastSlice << 13;				// LAST_ARRAY
	d[6] = d[7] = 0;
}

static uint32_t WrapMode( GLenum w ) { return w == 0x8370 ? 1 : w == 0x812F ? 2 : w == 0x812D ? 6 : 0; }
static uint32_t FilterMode( GLenum f ) { return ( f == GL_NEAREST || f == GL_NEAREST_MIPMAP_NEAREST || f == GL_NEAREST_MIPMAP_LINEAR ) ? 0 : 1; }
static void SSharp( uint32_t *d, GLenum ws, GLenum wt, GLenum minF, GLenum magF, int lastLevel = 0 )
{
	// мип-фильтр: *_MIPMAP_NEAREST — ближайший уровень, *_MIPMAP_LINEAR — смесь двух
	uint32_t mip = ( minF == 0x2700 || minF == 0x2701 ) ? 1 : ( minF == 0x2702 || minF == 0x2703 ) ? 2 : 0;
	if ( lastLevel <= 0 ) mip = 0;
	d[0] = WrapMode( ws ) | ( WrapMode( wt ) << 3 ) | ( 2u << 6 );
	d[1] = (uint32_t)( mip ? lastLevel * 256 : 0 ) << 12;		// MAX_LOD (4.8)
	d[2] = ( FilterMode( magF ) << 20 ) | ( FilterMode( minF ) << 22 ) | ( mip << 26 );
	d[3] = 0;
}
// те же поля есть и у текстуры, и у отдельного сэмплера
template <class S> static void SamplerOf( uint32_t *d, const S &s, const Texture *t )
{
	const int last = TexLastLevel( t );
	SSharp( d, s.wrapS, s.wrapT, s.minF, s.magF, last );
	d[0] = ( d[0] & ~( 7u << 6 ) ) | ( WrapMode( s.wrapR ) << 6 );
	if ( s.compare == 0x884E ) d[0] |= ( s.compareFunc & 7u ) << 12;		// COMPARE_REF_TO_TEXTURE
	uint32_t ratio = 0;
	while ( ratio < 4 && ( 2 << ratio ) <= s.aniso ) ratio++;
	if ( ratio && FilterMode( s.minF ) ) { d[0] |= ratio << 9; d[2] |= ( 2u << 20 ) | ( 2u << 22 ); }	// MAX_ANISO_RATIO, фильтры ANISO_*
	if ( d[1] )
	{
		const float lo = s.minLod < 0 ? 0 : s.minLod > last ? (float)last : s.minLod, hi = s.maxLod < lo ? lo : s.maxLod > last ? (float)last : s.maxLod;
		d[1] = (uint32_t)( lo * 256 ) | (uint32_t)( hi * 256 ) << 12;
	}
}

template <class S> static bool SamplerSet( S &s, GLenum p, float v )
{
	const GLenum e = (GLenum)(int)v;
	switch ( p )
	{
	case GL_TEXTURE_WRAP_S: s.wrapS = e; return true;
	case GL_TEXTURE_WRAP_T: s.wrapT = e; return true;
	case 0x8072: s.wrapR = e; return true;
	case GL_TEXTURE_MIN_FILTER: s.minF = e; return true;
	case GL_TEXTURE_MAG_FILTER: s.magF = e; return true;
	case 0x813A: s.minLod = v; return true;
	case 0x813B: s.maxLod = v; return true;
	case 0x884C: s.compare = e; return true;
	case 0x884D: s.compareFunc = e; return true;
	case 0x84FE: s.aniso = v < 1 ? 1 : v > 16 ? 16 : (int)v; return true;		// MAX_ANISOTROPY
	}
	return false;
}

// пустая текстура 1x1 (белая) — когда нужной нет
static Texture s_whiteTex, s_blackTex[TEX_KINDS];

// ---- FBO и рендербуферы ----
struct Attachment { GLuint name = 0; bool rb = false; int level = 0, slice = 0; };
static const int MAX_COLORS = 4;
struct Fbo { Attachment color[MAX_COLORS], depth; uint8_t draw = 1; int read = 0; };	// draw — какие цвета пишутся (glDrawBuffers)
static std::map<GLuint, Fbo> s_fbos;
static std::map<GLuint, Texture *> s_rbs;		// рендербуфер хранится как текстура
static GLuint s_boundRb;

// куда рисовать: цель цвета и глубины
struct Target
{
	void *color = NULL; int pitch = 0, w = 0, h = 0, rows = 0; uint32_t cbFormat = 0xA, cbNumber = 0, swap = 0;
	bool flipY = false;				// кадр на экран: строка 0 — сверху (у GL — снизу)
	void *depth = NULL; int dpitch = 0, drows = 0;
	struct Extra { void *mem = NULL; int pitch = 0, rows = 0; uint32_t cbFormat = 0, cbNumber = 0, swap = 0; } more[3];	// цвета 1..3
	uint32_t drawMask = 1;
	int scale = 1;					// во сколько раз цель больше координат программы (суперсэмплинг FBO 0)
};

static Texture Attached( const Attachment &a )
{
	Texture none;
	Texture *t = !a.name ? NULL : a.rb ? ( s_rbs.count( a.name ) ? s_rbs[a.name] : NULL ) : TexOf( a.name );
	if ( t ) t->usedFrame = s_frameNo;
	return t ? LevelView( t, a.level, a.slice ) : none;
}

// RoStation: поверхность EGL вне экрана (eglCreatePbufferSurface) заменяет собой FBO 0
static Texture *s_pbuffer, s_pbufferDepth;
static bool GetTarget( GLuint fboId, Target &t )
{
	if ( fboId == 0 && s_pbuffer && s_pbuffer->mem && s_pbufferDepth.mem )
	{
		const Texture *c = s_pbuffer;
		t.color = c->mem; t.pitch = c->pitch; t.w = c->w; t.h = c->h; t.rows = c->rows;
		t.depth = s_pbufferDepth.mem; t.dpitch = s_pbufferDepth.pitch; t.drows = s_pbufferDepth.rows;
		return true;
	}
	if ( fboId == 0 )
	{
		const bool ss = s_ssScale > 1;
		t.scale = s_ssScale;
		t.color = ss ? s_ssColor : s_fb[s_fbIdx];
		t.pitch = t.w = SCREEN_W * t.scale; t.h = t.rows = SCREEN_H * t.scale;
		t.cbFormat = 0xA; t.cbNumber = 0; t.swap = ss ? 0 : 1; t.flipY = true;	// большой буфер — RGBA, как текстура
		t.depth = ss ? s_ssDepth : s_screenDepth; t.dpitch = t.pitch; t.drows = t.rows;
		return true;
	}
	auto it = s_fbos.find( fboId );
	if ( it == s_fbos.end() ) return false;
	const Fbo &f = it->second;
	t.drawMask = 0;
	for ( int i = 0; i < MAX_COLORS; i++ )
	{
		Texture v = Attached( f.color[i] );
		if ( !v.mem || v.depth || !v.cbFormat ) { if ( f.color[i].name ) return false; continue; }
		if ( i == 0 )
		{
			t.color = v.mem; t.pitch = v.pitch; t.rows = v.rows;
			t.cbFormat = v.cbFormat; t.cbNumber = v.cbNumber; t.swap = v.bgra ? 1 : 0;
		}
		else t.more[i - 1] = { v.mem, v.pitch, v.rows, (uint32_t)v.cbFormat, (uint32_t)v.cbNumber, v.bgra ? 1u : 0u };
		if ( !t.w || v.w < t.w ) t.w = v.w;
		if ( !t.h || v.h < t.h ) t.h = v.h;
		t.drawMask |= f.draw & 1u << i;
	}
	Texture d = Attached( f.depth );
	if ( d.mem && d.depth )
	{
		t.depth = d.mem; t.dpitch = d.pitch; t.drows = d.rows;
		if ( !t.w ) { t.w = d.w; t.h = d.h; }
	}
	return t.w > 0;
}

// ---- состояние GL, нужное рисованию ----
static GLenum s_blendSrc = GL_ONE, s_blendDst = GL_ZERO, s_blendEq = 0x8006;
static GLenum s_blendSrcA = GL_ONE, s_blendDstA = GL_ZERO, s_blendEqA = 0x8006;
static GLenum s_cullFace = GL_BACK;
static GLfloat s_blendColor[4];
static GLenum s_depthFunc = GL_LESS;
static GLboolean s_depthMask = GL_TRUE;
static GLfloat s_polyFactor, s_polyUnits;		// glPolygonOffset: наклейки и оверлеи «над» поверхностью
static GLfloat s_depthNear = 0, s_depthFar = 1, s_clearDepth = 1;
static GLboolean s_colorMask[4] = { 1, 1, 1, 1 };
static GLint s_scissor[4] = { 0, 0, SCREEN_W, SCREEN_H };
static GLenum s_frontFace = GL_CCW;
struct Attrib { bool enabled = false; GLint size = 4; GLenum type = GL_FLOAT; GLboolean norm = 0; GLsizei stride = 0; GLuint buffer = 0; uintptr_t offset = 0; };
static Attrib s_attr[16];

static uint32_t BlendFactor( GLenum f )
{
	switch ( f )
	{
	case GL_ZERO: return 0; case GL_ONE: return 1; case GL_SRC_COLOR: return 2; case GL_ONE_MINUS_SRC_COLOR: return 3;
	case GL_SRC_ALPHA: return 4; case GL_ONE_MINUS_SRC_ALPHA: return 5; case GL_DST_ALPHA: return 6; case GL_ONE_MINUS_DST_ALPHA: return 7;
	case GL_DST_COLOR: return 8; case GL_ONE_MINUS_DST_COLOR: return 9; case GL_SRC_ALPHA_SATURATE: return 10;
	case GL_CONSTANT_COLOR: return 13; case GL_ONE_MINUS_CONSTANT_COLOR: return 14;
	case GL_CONSTANT_ALPHA: return 15; case GL_ONE_MINUS_CONSTANT_ALPHA: return 16;
	}
	return 1;
}
static uint32_t BlendFunc( GLenum e ) { return e == 0x800A ? 1 : e == 0x800B ? 4 : e == 0x8007 ? 2 : e == 0x8008 ? 3 : 0; }
static uint32_t StencilOp( GLenum e )
{
	switch ( e )
	{
	case 0: return 1; case 0x1E01: return 3; case 0x1E02: return 5; case 0x1E03: return 6;	// ZERO, REPLACE, INCR, DECR
	case 0x150A: return 7; case 0x8507: return 8; case 0x8508: return 9;					// INVERT, INCR_WRAP, DECR_WRAP
	}
	return 0;																				// KEEP
}
static uint32_t CompareFunc( GLenum f ) { return f >= 0x0200 && f <= 0x0207 ? f - 0x0200 : 1; }

// RoStation: вынесено из EmitTargetState, чтобы glClear тоже соблюдал GL_SCISSOR_TEST
static void EmitScissor( const Target &t, bool useGlState )
{
	uint32_t gsc[2] = { 0x80000000u, ( (uint32_t)t.h << 16 ) | (uint32_t)t.w };
	if ( useGlState && s_enabled[CapSlot( GL_SCISSOR_TEST )] )
	{
		int x0 = s_scissor[0] * t.scale, y0 = s_scissor[1] * t.scale;
		int x1 = ( s_scissor[0] + s_scissor[2] ) * t.scale, y1 = ( s_scissor[1] + s_scissor[3] ) * t.scale;
		if ( t.flipY ) { int a0 = t.h - y1, a1 = t.h - y0; y0 = a0; y1 = a1; }
		if ( x0 < 0 ) x0 = 0; if ( y0 < 0 ) y0 = 0; if ( x1 > t.w ) x1 = t.w; if ( y1 > t.h ) y1 = t.h;
		if ( x1 < x0 ) x1 = x0; if ( y1 < y0 ) y1 = y0;
		gsc[0] = 0x80000000u | (uint32_t)x0 | ( (uint32_t)y0 << 16 );
		gsc[1] = (uint32_t)x1 | ( (uint32_t)y1 << 16 );
	}
	SetRegs( 0x69, 0xA000, 0xA090, gsc, 2 );					// PA_SC_GENERIC_SCISSOR
}

// цель + окно + ножницы + глубина + смешивание; blendOn/depthOn — с учётом GL
static void EmitTargetState( const Target &t, bool useGlState )
{
	uint32_t mask = 0;
	const uint32_t one = useGlState ? ( ( s_colorMask[0] ? 1 : 0 ) | ( s_colorMask[1] ? 2 : 0 ) | ( s_colorMask[2] ? 4 : 0 ) | ( s_colorMask[3] ? 8 : 0 ) ) : 0xF;
	for ( uint32_t i = 0; i < 4; i++ )							// регистры цвета i идут с шагом 15
	{
		Target::Extra c;
		if ( i ) c = t.more[i - 1]; else c = { t.color, t.pitch, t.rows, t.cbFormat, t.cbNumber, t.swap };
		const uint32_t r = 0xA318 + 15 * i;
		if ( !c.mem ) { Ctx( r + 4, 0 ); continue; }			// формата нет — цель выключена
		Ctx( r, (uint32_t)( (uint64_t)(uintptr_t)c.mem >> 8 ) );	// CB_COLOR_BASE
		Ctx( r + 1, (uint32_t)( c.pitch / 8 - 1 ) );				// CB_COLOR_PITCH
		Ctx( r + 2, (uint32_t)( (size_t)c.pitch * c.rows / 64 - 1 ) );	// CB_COLOR_SLICE
		Ctx( r + 3, 0 );											// CB_COLOR_VIEW
		// BLEND_CLAMP: у форматов 0..1 цвет ограничивается до смешивания
		Ctx( r + 4, ( c.cbFormat << 2 ) | ( c.cbNumber << 8 ) | ( c.swap << 11 ) | ( c.cbNumber == 7 || c.cbNumber == 4 ? 0 : 1u << 15 ) );	// CB_COLOR_INFO
		Ctx( r + 5, 8 );											// CB_COLOR_ATTRIB: линейная раскладка
		if ( t.drawMask >> i & 1 ) mask |= one << ( 4 * i );
	}
	Ctx( 0xA08E, mask );										// CB_TARGET_MASK
	Ctx( 0xA08F, 0xF );											// CB_SHADER_MASK
	Ctx( 0xA202, ( 1u << 4 ) | ( 0xCCu << 16 ) );				// CB_COLOR_CONTROL
	bool blend = useGlState && s_enabled[CapSlot( GL_BLEND )];
	uint32_t bs = BlendFactor( s_blendSrc ), bd = BlendFactor( s_blendDst ), be = BlendFunc( s_blendEq );
	uint32_t bsA = BlendFactor( s_blendSrcA ), bdA = BlendFactor( s_blendDstA ), beA = BlendFunc( s_blendEqA );
	uint32_t sepA = ( bsA != bs || bdA != bd || beA != be ) ? ( 1u << 29 ) : 0;
	for ( uint32_t i = 0; i < 4; i++ ) Ctx( 0xA1E0 + i, blend ? ( bs | ( be << 5 ) | ( bd << 8 ) | ( bsA << 16 ) | ( beA << 21 ) | ( bdA << 24 ) | sepA | ( 1u << 30 ) ) : 0 );	// CB_BLEND0_CONTROL
	const uint32_t bc[4] = { F2U( s_blendColor[0] ), F2U( s_blendColor[1] ), F2U( s_blendColor[2] ), F2U( s_blendColor[3] ) };
	SetRegs( 0x69, 0xA000, 0xA105, bc, 4 );						// CB_BLEND_RED..ALPHA
	// глубина: Z_32_FLOAT, плитки Depth1DThin (индекс 5)
	bool depthOn = useGlState && t.depth && s_enabled[CapSlot( GL_DEPTH_TEST )];
	const size_t stBytes = (size_t)t.dpitch * t.drows;
	bool stencilOn = useGlState && t.depth && s_enabled[CapSlot( GL_STENCIL_TEST )];
	void *st = t.depth ? StencilOf( t.depth, stBytes, stencilOn ) : NULL;
	if ( !st ) stencilOn = false;
	if ( t.depth )
	{
		uint64_t da = (uint64_t)(uintptr_t)t.depth, sa = st ? (uint64_t)(uintptr_t)st : da;
		Ctx( 0xA00F, 2u << 4 );									// DB_DEPTH_INFO: 1D_TILED_THIN1
		Ctx( 0xA010, 3u | ( 5u << 20 ) );						// DB_Z_INFO
		Ctx( 0xA011, st ? ( 1u | ( 5u << 20 ) | ( 1u << 29 ) ) : 0 );	// DB_STENCIL_INFO: STENCIL_8, без HTILE
		const uint32_t db[4] = { (uint32_t)( da >> 8 ), (uint32_t)( sa >> 8 ), (uint32_t)( da >> 8 ), (uint32_t)( sa >> 8 ) };	// Z_READ, STENCIL_READ, Z_WRITE, STENCIL_WRITE
		SetRegs( 0x69, 0xA000, 0xA012, db, 4 );
		Ctx( 0xA016, (uint32_t)( t.dpitch / 8 - 1 ) | ( (uint32_t)( t.drows / 8 - 1 ) << 11 ) );
		Ctx( 0xA017, (uint32_t)( (size_t)t.dpitch * t.drows / 64 - 1 ) );
	}
	else
	{
		Ctx( 0xA010, 0 ); Ctx( 0xA011, 0 );
	}
	Ctx( 0xA002, 0 ); Ctx( 0xA005, 0 );
	Ctx( 0xA003, 2u | ( 2u << 2 ) | ( 2u << 4 ) );				// DB_RENDER_OVERRIDE: HiZ/HiS выкл
	Ctx( 0xA200, ( depthOn ? ( ( 1u << 1 ) | ( s_depthMask ? ( 1u << 2 ) : 0 ) | ( CompareFunc( s_depthFunc ) << 4 ) ) : 0 ) |
	             ( stencilOn ? ( 1u | ( 1u << 7 ) | ( CompareFunc( s_st[0].func ) << 8 ) | ( CompareFunc( s_st[1].func ) << 20 ) ) : 0 ) );	// DB_DEPTH_CONTROL
	if ( stencilOn )
	{
		uint32_t ops = 0, rm[2];
		for ( int i = 0; i < 2; i++ )
		{
			const StencilFace &f = s_st[i];
			ops |= ( StencilOp( f.ops[0] ) | ( StencilOp( f.ops[2] ) << 4 ) | ( StencilOp( f.ops[1] ) << 8 ) ) << ( 12 * i );	// FAIL, ZPASS, ZFAIL
			const int ref = f.ref < 0 ? 0 : f.ref > 255 ? 255 : f.ref;
			rm[i] = (uint32_t)ref | ( ( f.read & 0xFF ) << 8 ) | ( ( f.write & 0xFF ) << 16 ) | ( 1u << 24 );
		}
		Ctx( 0xA10B, ops );										// DB_STENCIL_CONTROL
		SetRegs( 0x69, 0xA000, 0xA10C, rm, 2 );					// DB_STENCILREFMASK, _BF
	}
	Ctx( 0xA000, 0 );
	// окно: GL — снизу вверх. В целях рендера строка 0 = низ (как у GL текстур), на экране — верх
	int vx = useGlState ? s_viewport[0] * t.scale : 0, vy = useGlState ? s_viewport[1] * t.scale : 0;
	int vw = useGlState ? s_viewport[2] * t.scale : t.w, vh = useGlState ? s_viewport[3] * t.scale : t.h;
	float ys = vh / 2.0f, yo = vy + vh / 2.0f;
	if ( t.flipY ) { ys = -ys; yo = t.h - yo; }
	const uint32_t vp[6] = { F2U( vw / 2.0f ), F2U( vx + vw / 2.0f ), F2U( ys ), F2U( yo ),
	                         F2U( ( s_depthFar - s_depthNear ) / 2 ), F2U( ( s_depthFar + s_depthNear ) / 2 ) };
	SetRegs( 0x69, 0xA000, 0xA10F, vp, 6 );
	Ctx( 0xA206, 0x43F );										// PA_CL_VTE_CNTL
	Ctx( 0xA204, 0 );											// PA_CL_CLIP_CNTL
	{
		// защитная полоса
		const uint32_t gb[4] = { F2U( 1.0f ), F2U( 1.0f ), F2U( 1.0f ), F2U( 1.0f ) };
		SetRegs( 0x69, 0xA000, 0xA2FA, gb, 4 );					// PA_CL_GB_VERT_CLIP/DISC, HORZ_CLIP/DISC
	}
	uint32_t su = 0;
	if ( useGlState )
	{
		const bool cull = s_enabled[CapSlot( GL_CULL_FACE )];
		// видеокарта считает обход в экранных координатах (Y вниз), GL — с Y вверх:
		// в целях без переворота (FBO) числа Y те же, значит обход виден зеркально
		bool cw = s_frontFace == GL_CW;
		if ( !t.flipY ) cw = !cw;
		su = ( cull && s_cullFace != GL_BACK ? 1u : 0 ) | ( cull && s_cullFace != GL_FRONT ? ( 1u << 1 ) : 0 ) | ( cw ? ( 1u << 2 ) : 0 );	// CULL_FRONT, CULL_BACK, FACE
	}
	// смещение глубины (glPolygonOffset). Глубина Z_32_FLOAT — как в Mesa radeonsi:
	// NEG_NUM_DB_BITS = -23, DB_IS_FLOAT_FMT, scale = factor * 16, offset = units
	if ( useGlState && t.depth && s_enabled[CapSlot( 0x8037 )] && ( s_polyFactor != 0.0f || s_polyUnits != 0.0f ) )
	{
		su |= ( 1u << 11 ) | ( 1u << 12 );						// POLY_OFFSET_FRONT/BACK_ENABLE
		Ctx( 0xA2DE, ( (uint32_t)-23 & 0xFF ) | ( 1u << 8 ) );	// PA_SU_POLY_OFFSET_DB_FMT_CNTL
		Ctx( 0xA2DF, 0 );										// PA_SU_POLY_OFFSET_CLAMP
		const uint32_t po[4] = { F2U( s_polyFactor * 16.0f ), F2U( s_polyUnits ), F2U( s_polyFactor * 16.0f ), F2U( s_polyUnits ) };
		SetRegs( 0x69, 0xA000, 0xA2E0, po, 4 );					// FRONT_SCALE, FRONT_OFFSET, BACK_SCALE, BACK_OFFSET
	}
	Ctx( 0xA205, su );											// PA_SU_SC_MODE_CNTL
	const uint32_t br = ( (uint32_t)t.h << 16 ) | (uint32_t)t.w;
	const uint32_t ssc[2] = { 0, br }, wsc[2] = { 0x80000000u, br };
	SetRegs( 0x69, 0xA000, 0xA00C, ssc, 2 );
	Ctx( 0xA080, 0 );
	SetRegs( 0x69, 0xA000, 0xA081, wsc, 2 );
	SetRegs( 0x69, 0xA000, 0xA094, wsc, 2 );
	EmitScissor( t, useGlState );
	Ctx( 0xA2D5, 0 );											// VGT_SHADER_STAGES_EN
}

// V# для атрибута по glVertexAttribPointer
static void VSharpAttrib( uint32_t *d, const Attrib &a )
{
	static float *s_zero;
	Buffer *b = a.enabled ? FindBuffer( a.buffer ) : NULL;
	if ( !b || !b->data )
	{
		if ( !s_zero ) { s_zero = (float *)GpuAlloc( 256, 256 ); s_zero[0] = s_zero[1] = s_zero[2] = 0; s_zero[3] = 1; }
		uint64_t za = (uint64_t)(uintptr_t)s_zero;
		d[0] = (uint32_t)za; d[1] = (uint32_t)( za >> 32 & 0xFFFF ); d[2] = 16;
		d[3] = SEL_RGBA | ( 7u << 12 ) | ( 14u << 15 );
		return;
	}
	b->usedFrame = s_frameNo;
	int size = a.size;
	bool bgra = size == 0x80E1;
	if ( bgra ) size = 4;
	uint32_t dfmt = 14, nfmt = 7, comp = 4;
	switch ( a.type )
	{
	case GL_FLOAT: { static const uint32_t f[5] = { 0, 4, 11, 13, 14 }; dfmt = f[size < 5 ? size : 4]; nfmt = 7; comp = 4; break; }
	case 0x140B: case 0x8D61: { static const uint32_t f[5] = { 0, 2, 5, 12, 12 }; dfmt = f[size < 5 ? size : 4]; nfmt = 7; comp = 2; break; }
	case GL_UNSIGNED_BYTE: { static const uint32_t f[5] = { 0, 1, 3, 10, 10 }; dfmt = f[size < 5 ? size : 4]; nfmt = a.norm ? 0 : 2; comp = 1; break; }
	case GL_BYTE: { static const uint32_t f[5] = { 0, 1, 3, 10, 10 }; dfmt = f[size < 5 ? size : 4]; nfmt = a.norm ? 1 : 3; comp = 1; break; }
	case GL_UNSIGNED_SHORT: { static const uint32_t f[5] = { 0, 2, 5, 12, 12 }; dfmt = f[size < 5 ? size : 4]; nfmt = a.norm ? 0 : 2; comp = 2; break; }
	case GL_SHORT: { static const uint32_t f[5] = { 0, 2, 5, 12, 12 }; dfmt = f[size < 5 ? size : 4]; nfmt = a.norm ? 1 : 3; comp = 2; break; }
	case 0x8368: case 0x8D9F: dfmt = 9; nfmt = a.type == 0x8368 ? ( a.norm ? 0 : 2 ) : ( a.norm ? 1 : 3 ); comp = 1; break;	// 2_10_10_10_REV
	default: break;
	}
	uint32_t elem = comp * ( size == 3 && comp < 4 ? 4 : size );
	uint32_t stride = a.stride ? (uint32_t)a.stride : elem;
	uint64_t va = (uint64_t)(uintptr_t)b->data + a.offset;
	// число целых вершин: последняя помещается, если после смещения хватает места на один элемент.
	uint32_t recs = 0;
	if ( a.offset + elem <= b->size )
		recs = stride ? (uint32_t)( ( b->size - a.offset - elem ) / stride + 1 ) : (uint32_t)( b->size - a.offset );
	uint32_t sel;
	if ( bgra ) sel = SEL_BGRA;
	else if ( size >= 4 ) sel = SEL_RGBA;
	else if ( size == 3 ) sel = 4u | ( 5u << 3 ) | ( 6u << 6 ) | ( 1u << 9 );
	else if ( size == 2 ) sel = 4u | ( 5u << 3 ) | ( 0u << 6 ) | ( 1u << 9 );
	else sel = 4u | ( 0u << 3 ) | ( 0u << 6 ) | ( 1u << 9 );
	d[0] = (uint32_t)va;
	d[1] = (uint32_t)( va >> 32 & 0xFFFF ) | ( stride << 16 );
	d[2] = recs;
	d[3] = sel | ( nfmt << 12 ) | ( dfmt << 15 );
}

static void *s_fetchCode[17], *s_fetchCodeI[2][17];
static void *FetchCodeIdx( int n, bool idx32 )
{
	if ( n < 1 || n > 16 ) return NULL;
	void *&c = s_fetchCodeI[idx32][n];
	if ( !c )
	{
		const unsigned char *code = idx32 ? g_fetchI32[n].code : g_fetchI16[n].code;
		unsigned size = idx32 ? g_fetchI32[n].size : g_fetchI16[n].size;
		c = GpuAlloc( size + 256, 256 );
		if ( c ) memcpy( c, code, size );
	}
	return c;
}
static void *FetchCode( int n )
{
	if ( n < 1 || n > 16 ) return NULL;
	if ( !s_fetchCode[n] )
	{
		s_fetchCode[n] = GpuAlloc( g_fetch[n].size + 256, 256 );
		if ( s_fetchCode[n] ) memcpy( s_fetchCode[n], g_fetch[n].code, g_fetch[n].size );
	}
	return s_fetchCode[n];
}

// пользовательские SGPR и расширенная таблица по слотам .sb
static void FillSlots( const Shader *sh, uint32_t *ud, uint8_t *ext, void *cbMem, int cbSize, void *fetch, void *vtable,
                       const Program *p, int kind = TEX_2D, const int *units = NULL )
{
	for ( uint32_t s : sh->slots )
	{
		uint32_t type = s & 0xFF, api = ( s >> 8 ) & 0xFF, reg = ( s >> 16 ) & 0xFF;
		uint32_t v[8] = {};
		int n = 0;
		if ( type == 0x12 && fetch ) { uint64_t a = (uint64_t)(uintptr_t)fetch; v[0] = (uint32_t)a; v[1] = (uint32_t)( a >> 32 ); n = 2; }
		else if ( type == 0x17 && vtable ) { uint64_t a = (uint64_t)(uintptr_t)vtable; v[0] = (uint32_t)a; v[1] = (uint32_t)( a >> 32 ); n = 2; }
		else if ( type == 0x02 && cbMem )
		{
			uint64_t a = (uint64_t)(uintptr_t)cbMem;
			v[0] = (uint32_t)a; v[1] = (uint32_t)( a >> 32 & 0xFFFF ); v[2] = (uint32_t)cbSize;
			v[3] = SEL_RGBA | ( 7u << 12 ) | ( 14u << 15 ); n = 4;
		}
		else if ( type == 0x00 || type == 0x01 )
		{
			int unit = units && api < 16 ? units[api] : p && api < 16 ? p->samplerUnit[api] : (int)api;
			Texture *t = TexOf( s_bound[kind][unit & 31] );
			// незагруженная текстура по правилам GL чёрная; у готовых шейдеров PS4GL — белая
			if ( !t || !t->mem ) t = sh->tableReg < 0 && !units ? &s_whiteTex : &s_blackTex[kind];
			t->usedFrame = s_frameNo;
			if ( type == 0x00 ) { TSharp( v, t ); n = 8; }
			else
			{
				GLuint so = s_boundSampler[unit & 31];
				auto sm = so ? s_samplers.find( so ) : s_samplers.end();
				if ( sm != s_samplers.end() ) SamplerOf( v, sm->second, t ); else SamplerOf( v, *t, t );
				n = 4;
			}
		}
		else if ( type == 0x1B && ext ) { uint64_t a = (uint64_t)(uintptr_t)ext; v[0] = (uint32_t)a; v[1] = (uint32_t)( a >> 32 ); n = 2; }
		for ( int i = 0; i < n; i++ )
		{
			uint32_t r = reg + i;
			if ( r < 16 ) ud[r] = v[i];
			else if ( ext ) memcpy( ext + ( r - 16 ) * 4, &v[i], 4 );
		}
	}
}

// RoStation: таблица ресурсов шейдера, собранного на консоли: привязка N лежит со смещением
// N * RS_BINDING_STRIDE; 0 — константы (V#), дальше текстуры (T#, через 32 байта S#)
static void FillTable( const Shader *sh, uint32_t *ud, void *cbMem, int cbSize, const Program *p, const int *units )
{
	if ( sh->tableReg < 0 ) return;
	int top = sh->cbBinding;
	for ( auto &sd : sh->samplers ) if ( sd.binding > top ) top = sd.binding;
	for ( auto &b : sh->blocks ) if ( b.binding > top ) top = b.binding;
	const size_t bytes = (size_t)( top + 1 ) * RS_BINDING_STRIDE;
	uint8_t *tab = (uint8_t *)Upload( NULL, bytes );
	if ( !tab ) return;
	memset( tab, 0, bytes );
	uint64_t a = (uint64_t)(uintptr_t)cbMem;
	const uint32_t cb[4] = { (uint32_t)a, (uint32_t)( a >> 32 & 0xFFFF ), (uint32_t)cbSize, SEL_RGBA | ( 7u << 12 ) | ( 14u << 15 ) };
	if ( cbMem ) memcpy( tab + sh->cbBinding * RS_BINDING_STRIDE, cb, 16 );
	Shader one;
	for ( auto &sd : sh->samplers )
	{
		uint32_t d[16] = {};
		one.slots = { (uint32_t)sd.index << 8, 0x01u | (uint32_t)sd.index << 8 | 8u << 16 };	// T# в d[0..7], S# в d[8..11]
		FillSlots( &one, d, NULL, NULL, 0, NULL, NULL, p, KindOfSampler( sd.glType ), units );
		memcpy( tab + sd.binding * RS_BINDING_STRIDE, d, 48 );
	}
	for ( auto &b : sh->blocks )
	{
		int slot = 0;
		for ( auto &k : p->blocks ) if ( k.name == b.name ) slot = k.slot;
		const UniformRange &r = s_uniformBuffers[slot];
		Buffer *buf = FindBuffer( r.buffer );
		// без буфера чтение даёт нули: у V# ноль записей
		uint32_t d[4] = { 0, 0, 0, cb[3] };
		if ( buf && buf->data && r.offset < buf->size )
		{
			const size_t left = buf->size - r.offset;
			const uint64_t at = (uint64_t)(uintptr_t)buf->data + r.offset;
			buf->usedFrame = s_frameNo;
			d[0] = (uint32_t)at; d[1] = (uint32_t)( at >> 32 & 0xFFFF ); d[2] = (uint32_t)( r.size && r.size < left ? r.size : left );
		}
		memcpy( tab + b.binding * RS_BINDING_STRIDE, d, 16 );
	}
	ud[sh->tableReg] = (uint32_t)(uintptr_t)tab;
}

static uint32_t PrimType( GLenum mode )
{
	switch ( mode ) { case GL_POINTS: return 1; case GL_LINES: return 2; case GL_LINE_STRIP: return 3; case GL_TRIANGLE_STRIP: return 6; case GL_TRIANGLE_FAN: return 5; }
	return 4;
}

static void DrawCommon( GLenum mode, GLsizei count, bool indexed, GLenum itype, const void *indices, GLint baseVertex, GLint first, GLsizei instances = 1 )
{
	if ( mode > GL_TRIANGLE_FAN ) { GlError( GL_INVALID_ENUM ); return; }
	if ( indexed && itype != GL_UNSIGNED_BYTE && itype != GL_UNSIGNED_SHORT && itype != GL_UNSIGNED_INT ) { GlError( GL_INVALID_ENUM ); return; }
	if ( count < 0 || first < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( instances < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( count == 0 || instances == 0 || s_video < 0 ) return;
	Program *p = CurProgram();
	Shader *vs = p && p->linked && s_shaders.count( p->vs ) ? s_shaders[p->vs] : NULL;
	Shader *ps = p && p->linked && s_shaders.count( p->ps ) ? s_shaders[p->ps] : NULL;
	Target t;
	if ( !vs || !ps ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( !GetTarget( s_drawFbo, t ) ) { GlError( GL_INVALID_FRAMEBUFFER_OPERATION ); return; }
	if ( !CmdRoom( 600 ) ) return;
	GLuint ibName = s_boundBuffer[1];
	if ( indexed && ibName && p->nAttribs == 0 ) if ( Buffer *ib = FindBuffer( ibName ) ) BufferSync( ib );	// индексы прочтёт процессор
	if ( indexed && itype == GL_UNSIGNED_BYTE )
	{
		// байтовых индексов загрузчик не читает: расширяем до 16 бит в данных кадра
		const uint8_t *src = (const uint8_t *)indices;
		if ( ibName )
		{
			Buffer *ib = FindBuffer( ibName );
			uintptr_t off = (uintptr_t)indices;
			if ( ib ) BufferSync( ib );
			src = ib && ib->data && off + (size_t)count <= ib->size ? (const uint8_t *)ib->data + off : NULL;
		}
		uint16_t *wide = src ? (uint16_t *)Upload( NULL, (size_t)count * 2, 16 ) : NULL;
		if ( !wide ) return;
		for ( GLsizei k = 0; k < count; k++ ) wide[k] = src[k];
		indices = wide; ibName = 0; itype = GL_UNSIGNED_SHORT;
	}
	// то, что нарисовали в прошлую цель, могло остаться в кэше цвета: если читать её
	// как текстуру сразу, получаются рваные полосы
	if ( s_fbChanged ) { FlushCaches(); s_fbChanged = false; }
	EmitTargetState( t, true );
	// связь VS -> PS и форматы вывода — из заголовков .sb
	Ctx( 0xA1B1, vs->hdr[6] );									// SPI_VS_OUT_CONFIG
	Ctx( 0xA1C3, 4 );											// SPI_SHADER_POS_FORMAT
	Ctx( 0xA1C5, ps->hdr[7] );									// SPI_SHADER_COL_FORMAT
	uint32_t shaderMask = 0;
	for ( int k = 0; k < 4; k++ ) if ( ps->hdr[7] >> ( 4 * k ) & 15 ) shaderMask |= 15u << ( 4 * k );
	Ctx( 0xA08F, shaderMask );									// CB_SHADER_MASK: какие цвета выдаёт шейдер
	Ctx( 0xA1B3, ps->hdr[8] ); Ctx( 0xA1B4, ps->hdr[9] );		// SPI_PS_INPUT_ENA / ADDR
	Ctx( 0xA1B6, (uint32_t)p->nPsInputs );						// SPI_PS_IN_CONTROL
	Ctx( 0xA203, ps->hdr[12] );									// DB_SHADER_CONTROL
	for ( int k = 0; k < p->nPsInputs && k < 32; k++ ) Ctx( 0xA191 + k, (uint32_t)p->psInputParam[k] );
	// VS: загрузчик, таблица V#, константы
	uint32_t vsud[16] = {};
	void *vtab = NULL;
	// DRAW_INDEX_2 на PS4 вешает видеокарту, поэтому индексы читает сам загрузчик вершин:
	// рисуем DRAW_INDEX_AUTO, а номер вершины v0 служит адресом в буфере индексов
	bool emu = indexed && p->nAttribs > 0;
	bool idx32 = itype == GL_UNSIGNED_INT;
	uint32_t isz = idx32 ? 4 : 2;
	uint64_t emuIa = 0;
	uint32_t emuBytes = 0;
	const uint8_t *indexSrc = (const uint8_t *)indices;			// индексы в памяти процессора
	if ( indexed && ibName )
	{
		Buffer *ib = FindBuffer( ibName );
		uintptr_t off = (uintptr_t)indices;
		indexSrc = ib && ib->data && off + (size_t)count * isz <= ib->size ? (const uint8_t *)ib->data + off : NULL;
		if ( indexSrc ) ib->usedFrame = s_frameNo;
	}
	if ( indexed && !indexSrc ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( emu )
	{
		emuBytes = (uint32_t)count * isz;
		emuIa = ibName ? (uint64_t)(uintptr_t)indexSrc : (uint64_t)(uintptr_t)Upload( indexSrc, emuBytes, 16 );
		if ( !emuIa ) return;
	}
	int seqFirst = -1;			// без атрибутов: индексы должны идти подряд, тогда рисуем без них
	if ( indexed && !emu )
	{
		uint32_t v0 = idx32 ? ( (const uint32_t *)indexSrc )[0] : ( (const uint16_t *)indexSrc )[0];
		bool seq = true;
		for ( int k = 1; k < count && seq; k++ )
			seq = ( idx32 ? ( (const uint32_t *)indexSrc )[k] : ( (const uint16_t *)indexSrc )[k] ) == v0 + (uint32_t)k;
		if ( !seq )
		{
			static int s_said;
			if ( s_said++ < 5 ) ps4glLog( "ps4gl: indexed draw without vertex attributes and with non-sequential indices is not supported" );
			GlError( GL_INVALID_OPERATION );
			return;
		}
		seqFirst = (int)v0 + baseVertex;
	}
	if ( p->nAttribs > 0 )
	{
		uint32_t tab[17 * 4];
		for ( int k = 0; k < p->nAttribs; k++ ) VSharpAttrib( tab + 4 * k, s_attr[p->vsAttribLoc[k] & 15] );
		int n = p->nAttribs;
		if ( emu )
		{
			// базовая вершина — сдвигом начала V# атрибутов
			for ( int k = 0; k < n && baseVertex > 0; k++ )
			{
				uint32_t *d = tab + 4 * k;
				uint32_t stride = d[1] >> 16;
				if ( !stride ) continue;
				uint64_t base = ( d[0] | (uint64_t)( d[1] & 0xFFFF ) << 32 ) + (uint64_t)baseVertex * stride;
				d[0] = (uint32_t)base; d[1] = (uint32_t)( base >> 32 & 0xFFFF ) | ( stride << 16 );
				d[2] = d[2] > (uint32_t)baseVertex ? d[2] - (uint32_t)baseVertex : 0;
			}
			uint32_t *d = tab + 4 * n;									// V# буфера индексов
			d[0] = (uint32_t)emuIa; d[1] = (uint32_t)( emuIa >> 32 & 0xFFFF );
			d[2] = emuBytes; d[3] = SEL_RGBA | ( 4u << 12 ) | ( 4u << 15 );	// 32 бита, UINT (для ushort/dword без формата)
			n++;
		}
		vtab = Upload( tab, 16 * n, 16 );
	}
	void *vcb = Upload( p->vsCB.data(), p->vsCB.size() );
	FillSlots( vs, vsud, NULL, vcb, (int)p->vsCB.size(), emu ? FetchCodeIdx( p->nAttribs, idx32 ) : FetchCode( p->nAttribs ), vtab, p );
	FillTable( vs, vsud, vcb, (int)p->vsCB.size(), p, p->samplerUnitVs );
	uint64_t a = (uint64_t)(uintptr_t)vs->code;
	const uint32_t vsr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), vs->hdr[4], vs->hdr[5] };
	SetRegs( 0x76, 0x2C00, 0x2C48, vsr, 4 );
	SetRegs( 0x76, 0x2C00, 0x2C4C, vsud, 16 );
	// PS: текстуры, сэмплеры, константы (часть — в расширенной таблице)
	uint32_t psud[16] = {};
	uint8_t *ext = (uint8_t *)Upload( NULL, 1024 );				// до 16 текстур: константы с 720 байт
	if ( ext ) memset( ext, 0, 1024 );
	void *pcb = Upload( p->psCB.data(), p->psCB.size() );
	FillSlots( ps, psud, ext, pcb, (int)p->psCB.size(), NULL, NULL, p );
	FillTable( ps, psud, pcb, (int)p->psCB.size(), p, p->samplerUnit );
	a = (uint64_t)(uintptr_t)ps->code;
	const uint32_t psr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), ps->hdr[4], ps->hdr[5] };
	SetRegs( 0x76, 0x2C00, 0x2C08, psr, 4 );
	SetRegs( 0x76, 0x2C00, 0x2C0C, psud, 16 );
	// рисуем
	s_perf.draws++; if ( instances > 1 ) s_perf.instanced++;
	Uc( 0xC242, PrimType( mode ) );								// VGT_PRIMITIVE_TYPE
	Ctx( 0xA100, 0xFFFFFFFFu ); Ctx( 0xA101, 0 );				// VGT_MAX/MIN_VTX_INDX
	Ctx( 0xA2A8, 1 );											// VGT_INSTANCE_STEP_RATE_0: шейдер берёт номер копии из v1 = номер / шаг
	Ctx( 0xA102, emu ? 0u : seqFirst >= 0 ? (uint32_t)seqFirst : (uint32_t)first );	// VGT_INDX_OFFSET
	*s_cmd++ = Pkt3( 0x2F, 1 ); *s_cmd++ = (uint32_t)instances;	// NUM_INSTANCES
	*s_cmd++ = Pkt3( 0x2D, 2 ); *s_cmd++ = (uint32_t)count; *s_cmd++ = 2;	// DRAW_INDEX_AUTO
	if ( s_drawFbo == 0 ) s_frameDrawsFb0++;
}

// ---- перенос (glBlitFramebuffer): прямоугольник с текстурой ----
static void *s_blitVs, *s_blitPs, *s_clearPs;
static void BlitTexture( const Texture *src, const Target &t, GLint sx0, GLint sy0, GLint sx1, GLint sy1, GLint dx0, GLint dy0, GLint dx1, GLint dy1, GLenum filter, bool scissor = false )
{
	FlushCaches();						// источник только что был целью рендера
	EmitTargetState( t, false );
	if ( scissor ) EmitScissor( t, true );
	// вершины: позиция (в координатах цели -> NDC) и u, v источника
	auto nx = [&]( float x ) { return x / t.w * 2.0f - 1.0f; };
	auto ny = [&]( float y ) { return y / t.h * 2.0f - 1.0f; };
	float u0 = (float)sx0 / src->w, u1 = (float)sx1 / src->w, v0 = (float)sy0 / src->h, v1 = (float)sy1 / src->h;
	const float q[6][8] = {
		{ nx( dx0 ), ny( dy0 ), 0, 1, u0, v0, 0, 0 }, { nx( dx1 ), ny( dy0 ), 0, 1, u1, v0, 0, 0 }, { nx( dx0 ), ny( dy1 ), 0, 1, u0, v1, 0, 0 },
		{ nx( dx1 ), ny( dy0 ), 0, 1, u1, v0, 0, 0 }, { nx( dx1 ), ny( dy1 ), 0, 1, u1, v1, 0, 0 }, { nx( dx0 ), ny( dy1 ), 0, 1, u0, v1, 0, 0 },
	};
	void *vb = Upload( q, sizeof( q ), 256 );
	if ( !vb ) return;
	Ctx( 0xA1B1, 0 ); Ctx( 0xA1C3, 4 ); Ctx( 0xA1C5, 9 );		// 1 параметр, позиция, цвет 32_ABGR
	Ctx( 0xA191, 0 ); Ctx( 0xA1B3, 2 ); Ctx( 0xA1B4, 2 ); Ctx( 0xA1B6, 1 ); Ctx( 0xA203, 0x10 );
	uint64_t a = (uint64_t)(uintptr_t)s_blitVs, va = (uint64_t)(uintptr_t)vb;
	const uint32_t vsr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), ( 2u << 0 ) | ( 1u << 6 ), 4u << 1 };
	SetRegs( 0x76, 0x2C00, 0x2C48, vsr, 4 );
	const uint32_t vsh[4] = { (uint32_t)va, (uint32_t)( va >> 32 & 0xFFFF ) | ( 32u << 16 ), 6, SEL_RGBA | ( 7u << 12 ) | ( 14u << 15 ) };
	SetRegs( 0x76, 0x2C00, 0x2C4C, vsh, 4 );
	a = (uint64_t)(uintptr_t)s_blitPs;
	const uint32_t psr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), ( 1u << 0 ) | ( 2u << 6 ), 12u << 1 };
	SetRegs( 0x76, 0x2C00, 0x2C08, psr, 4 );
	uint32_t ud[12];
	TSharp( ud, src );
	SSharp( ud + 8, 0x812F, 0x812F, filter, filter );
	SetRegs( 0x76, 0x2C00, 0x2C0C, ud, 12 );
	Uc( 0xC242, 4 );
	Ctx( 0xA100, 0xFFFFFFFFu ); Ctx( 0xA101, 0 ); Ctx( 0xA102, 0 );
	*s_cmd++ = Pkt3( 0x2F, 1 ); *s_cmd++ = 1;
	*s_cmd++ = Pkt3( 0x2D, 2 ); *s_cmd++ = 6; *s_cmd++ = 2;
	FlushCaches();
}

static void DoBlit( GLint sx0, GLint sy0, GLint sx1, GLint sy1, GLint dx0, GLint dy0, GLint dx1, GLint dy1, GLenum filter )
{
	auto it = s_fbos.find( s_readFbo );
	if ( it == s_fbos.end() ) { GlError( GL_INVALID_FRAMEBUFFER_OPERATION ); return; }
	const int from = it->second.read;
	Texture view = from >= 0 ? Attached( it->second.color[from] ) : Texture(), *src = &view;
	Target t;
	if ( from < 0 ) return;
	if ( !src->mem || !GetTarget( s_drawFbo, t ) ) { GlError( GL_INVALID_FRAMEBUFFER_OPERATION ); return; }
	if ( !CmdRoom( 600 ) ) return;
	BlitTexture( src, t, sx0, sy0, sx1, sy1, dx0 * t.scale, dy0 * t.scale, dx1 * t.scale, dy1 * t.scale, filter, true );
	if ( s_drawFbo == 0 ) s_frameDrawsFb0++;
}

// Сжать большой буфер в настоящий кадр экрана. Строка 0 буфера — верх картинки.
// Место в буфере команд не проверяем: рисования всегда оставляют запас в 1024 слова.
static void ResolveSupersampling()
{
	Texture src;
	src.w = src.pitch = SCREEN_W * s_ssScale;
	src.h = src.rows = SCREEN_H * s_ssScale;
	src.sel = SEL_RGBA;
	src.mem = s_ssColor;
	Target t;
	t.color = s_fb[s_fbIdx];
	t.pitch = t.w = SCREEN_W; t.h = t.rows = SCREEN_H;
	t.swap = 1; t.flipY = true;
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );		// цель сменила размер (как при очистке)
	BlitTexture( &src, t, 0, 0, src.w, src.h, 0, SCREEN_H, SCREEN_W, 0, GL_LINEAR );
}

// Очистка цели. Быстрый путь — прямоугольник на всю цель самой видеокартой
// (заливка DMA в 1080p стоит порядка 20 мс на кадр). Цвет — шейдер g_clearPs из s0..s3,
// глубина — z в вершинах через обычное окно вывода.
static void ClearOne( Target &t, GLbitfield mask, const GLfloat *rgba );
// only — номер одного цвета (glClearBuffer*), -1 — все, что включены в glDrawBuffers
static void DoClear( GLbitfield mask, int only = -1, const GLfloat *rgba = s_clearColor )
{
	Target t;
	if ( !GetTarget( s_drawFbo, t ) ) return;
	if ( !( mask & GL_COLOR_BUFFER_BIT ) ) { ClearOne( t, mask, rgba ); return; }
	const uint32_t colors = only < 0 ? t.drawMask : t.drawMask & 1u << only;
	Target one = t;
	for ( Target::Extra &e : one.more ) e = Target::Extra();
	one.drawMask = 1;
	bool any = false;
	for ( int i = 0; i < 4; i++ )
	{
		if ( !( colors >> i & 1 ) ) continue;
		if ( i ) { const Target::Extra &e = t.more[i - 1]; one.color = e.mem; one.pitch = e.pitch; one.rows = e.rows; one.cbFormat = e.cbFormat; one.cbNumber = e.cbNumber; one.swap = e.swap; }
		ClearOne( one, any ? GL_COLOR_BUFFER_BIT : mask, rgba );
		any = true;
	}
	if ( !any && ( mask & ~GL_COLOR_BUFFER_BIT ) ) ClearOne( t, mask & ~GL_COLOR_BUFFER_BIT, rgba );
}
static void ClearOne( Target &t, GLbitfield mask, const GLfloat *rgba )
{
	if ( !CmdRoom( 4096 ) ) return;
	bool doColor = ( mask & GL_COLOR_BUFFER_BIT ) != 0, doDepth = ( mask & GL_DEPTH_BUFFER_BIT ) && t.depth;
	bool doStencil = ( mask & 0x400 ) && t.depth && ( s_st[0].write & 0xFF );
	if ( doStencil && !StencilOf( t.depth, (size_t)t.dpitch * t.drows, true ) ) { GlError( GL_OUT_OF_MEMORY ); doStencil = false; }
	// буфер глубины другого размера, чем цель: прямоугольник накроет его не целиком — заливаем DMA
	if ( doDepth && !s_enabled[CapSlot( GL_SCISSOR_TEST )] && ( t.dpitch > t.pitch + 64 || t.drows > t.rows + 64 || t.dpitch < t.w || t.drows < t.h ) )
	{
		FlushCaches();
		DmaFill( t.depth, F2U( s_clearDepth ), (size_t)t.dpitch * t.drows * 4 );
		doDepth = false;
		if ( !doColor && !doStencil ) return;
	}
	if ( !doColor && !doDepth && !doStencil ) return;
	// Тень регистров здесь надо забыть: с ней очистка ложилась только в часть цели
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );
	EmitTargetState( t, false );
	EmitScissor( t, true );
	uint32_t cm = doColor ? ( ( s_colorMask[0] ? 1 : 0 ) | ( s_colorMask[1] ? 2 : 0 ) | ( s_colorMask[2] ? 4 : 0 ) | ( s_colorMask[3] ? 8 : 0 ) ) : 0;
	Ctx( 0xA08E, cm );												// CB_TARGET_MASK
	Ctx( 0xA1E0, 0 );												// без смешивания
	Ctx( 0xA200, ( doDepth ? ( ( 1u << 1 ) | ( 1u << 2 ) | ( 7u << 4 ) ) : 0 ) | ( doStencil ? ( 1u | ( 7u << 8 ) ) : 0 ) );	// запись, ALWAYS
	if ( doStencil )
	{
		Ctx( 0xA10B, 3u | ( 3u << 4 ) | ( 3u << 8 ) );				// REPLACE
		const uint32_t m = ( (uint32_t)s_clearStencil & 0xFF ) | ( 0xFFu << 8 ) | ( ( s_st[0].write & 0xFF ) << 16 ) | ( 1u << 24 );
		const uint32_t rm[2] = { m, m };
		SetRegs( 0x69, 0xA000, 0xA10C, rm, 2 );
	}
	// z_окна = z * (f-n)/2 + (f+n)/2 = clearDepth
	float zr = s_depthFar - s_depthNear;
	float zn = zr != 0.0f ? ( 2.0f * s_clearDepth - ( s_depthFar + s_depthNear ) ) / zr : 1.0f;
	if ( zn > 1.0f ) zn = 1.0f;
	if ( zn < -1.0f ) zn = -1.0f;
	const float q[6][8] = {
		{ -1, -1, zn, 1, 0, 0, 0, 0 }, { 1, -1, zn, 1, 0, 0, 0, 0 }, { -1, 1, zn, 1, 0, 0, 0, 0 },
		{ 1, -1, zn, 1, 0, 0, 0, 0 }, { 1, 1, zn, 1, 0, 0, 0, 0 }, { -1, 1, zn, 1, 0, 0, 0, 0 },
	};
	void *vb = Upload( q, sizeof( q ), 256 );
	if ( !vb ) return;
	Ctx( 0xA1B1, 0 ); Ctx( 0xA1C3, 4 ); Ctx( 0xA1C5, 4 );			// 1 параметр, позиция, цвет FP16
	Ctx( 0xA191, 0 ); Ctx( 0xA1B3, 2 ); Ctx( 0xA1B4, 2 ); Ctx( 0xA1B6, 1 ); Ctx( 0xA203, 0x10 );
	uint64_t a = (uint64_t)(uintptr_t)s_blitVs, va = (uint64_t)(uintptr_t)vb;
	const uint32_t vsr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), ( 2u << 0 ) | ( 1u << 6 ), 4u << 1 };
	SetRegs( 0x76, 0x2C00, 0x2C48, vsr, 4 );
	const uint32_t vsh[4] = { (uint32_t)va, (uint32_t)( va >> 32 & 0xFFFF ) | ( 32u << 16 ), 6, SEL_RGBA | ( 7u << 12 ) | ( 14u << 15 ) };
	SetRegs( 0x76, 0x2C00, 0x2C4C, vsh, 4 );
	a = (uint64_t)(uintptr_t)s_clearPs;
	const uint32_t psr[4] = { (uint32_t)( a >> 8 ), (uint32_t)( a >> 40 ), 0u, 4u << 1 };	// 4 VGPR, 8 SGPR; USER_SGPR = 4
	SetRegs( 0x76, 0x2C00, 0x2C08, psr, 4 );
	const uint32_t col[4] = { F2U( rgba[0] ), F2U( rgba[1] ), F2U( rgba[2] ), F2U( rgba[3] ) };
	SetRegs( 0x76, 0x2C00, 0x2C0C, col, 4 );
	Uc( 0xC242, 4 );
	Ctx( 0xA100, 0xFFFFFFFFu ); Ctx( 0xA101, 0 ); Ctx( 0xA102, 0 );
	*s_cmd++ = Pkt3( 0x2F, 1 ); *s_cmd++ = 1;
	*s_cmd++ = Pkt3( 0x2D, 2 ); *s_cmd++ = 6; *s_cmd++ = 2;
	if ( doColor && s_drawFbo == 0 ) s_clearedBackThisFrame = true;
}

static void *GpuCopy( const void *code, size_t bytes )
{
	void *p = GpuAlloc( bytes + 256, 256 );
	if ( p ) memcpy( p, code, bytes );
	return p;
}

static void DrawInit()
{
	for ( int i = 0; i < 2; i++ ) s_upload[i] = (uint8_t *)GpuAlloc( UPLOAD_BYTES, 0x10000 );
	s_blitVs = GpuCopy( g_blitVs, sizeof( g_blitVs ) );
	s_blitPs = GpuCopy( g_blitPs, sizeof( g_blitPs ) );
	s_clearPs = GpuCopy( g_clearPs, sizeof( g_clearPs ) );
	s_whiteTex.w = s_whiteTex.h = 1; s_whiteTex.pitch = 64; s_whiteTex.rows = 8; s_whiteTex.bpe = 4;
	s_whiteTex.sel = SEL_RGBA;			// без этого все каналы = 0 (прозрачно-чёрная «белая» заглушка)
	s_whiteTex.mipPitch[0] = 64; s_whiteTex.mipW[0] = s_whiteTex.mipH[0] = s_whiteTex.mipD[0] = 1; s_whiteTex.mipSlice[0] = 256;
	void *black = GpuAlloc( 64 * 8 * 4, 0x10000 );		// хватает и на шесть граней куба
	if ( black ) { uint32_t *b = (uint32_t *)black; for ( int i = 0; i < 64 * 8; i++ ) b[i] = 0xFF000000u; }
	for ( int k = 0; k < TEX_KINDS; k++ ) { s_blackTex[k] = s_whiteTex; s_blackTex[k].kind = k; s_blackTex[k].layers = k == TEX_CUBE ? 6 : 1; s_blackTex[k].mem = black; }
	s_whiteTex.mem = GpuAlloc( 64 * 8 * 4, 0x10000 );
	if ( s_whiteTex.mem ) memset( s_whiteTex.mem, 0xFF, 64 * 8 * 4 );
}
static void DrawFrameReset() { s_uploadOff = 0; }

// ---- объекты массивов вершин (VAO). Рабочее состояние лежит в s_attr и s_boundBuffer[1],
// а при смене объекта копируется: так рисованию не приходится каждый раз искать VAO ----
struct Vao { Attrib attr[16]; GLuint elements = 0; bool used = false; };
static std::map<GLuint, Vao> s_vaos;				// 0 — объект по умолчанию
static GLuint s_curVao;
static GLint s_packAlign = 4;						// glPixelStorei( GL_PACK_ALIGNMENT )

static bool CapOk( GLenum cap )
{
	switch ( cap )
	{
	case GL_BLEND: case GL_CULL_FACE: case GL_DEPTH_TEST: case GL_DITHER: case GL_POLYGON_OFFSET_FILL:
	case GL_SAMPLE_ALPHA_TO_COVERAGE: case GL_SAMPLE_COVERAGE: case GL_SCISSOR_TEST: case GL_STENCIL_TEST:
	case 0x8D69: case 0x8C89: return true;			// PRIMITIVE_RESTART_FIXED_INDEX, RASTERIZER_DISCARD
	}
	return false;
}

// =====================================================================
// Функции GL
// =====================================================================
// Собранные шейдеры лежат на диске: собрать один — десятки миллисекунд на процессоре консоли,
// а у большой программы их сотни. Ключ — отпечаток текста, вида, старшей половины адреса и версии сборки.
// Запись: "RSS1", ключ (16 байт), длина, данные. Оборванный хвост файла просто не читается.
static std::map<std::pair<uint64_t, uint64_t>, std::string> s_shaderCache;
static FILE *s_cacheFile;
static bool s_cacheRead;
static struct { int built, cached; uint64_t us; } s_shaderStat;
template<class T> static void Put( std::string &o, const T &v ) { o.append( (const char *)&v, sizeof( T ) ); }
static void Put( std::string &o, const std::string &v ) { Put( o, (uint32_t)v.size() ); o += v; }
struct Reader
{
	const char *p, *e; bool ok = true;
	template<class T> void get( T &v ) { if ( (size_t)( e - p ) < sizeof( T ) ) { ok = false; memset( &v, 0, sizeof( T ) ); return; } memcpy( &v, p, sizeof( T ) ); p += sizeof( T ); }
	uint32_t n() { uint32_t v; get( v ); if ( v > (size_t)( e - p ) ) { ok = false; v = 0; } return v; }
	void get( std::string &v ) { const uint32_t k = n(); v.assign( p, k ); p += k; }
};
static std::string Pack( const RsShader &r )
{
	std::string o;
	Put( o, std::string( (const char *)r.code.data(), r.code.size() ) );
	Put( o, std::string( (const char *)r.regs.data(), r.regs.size() * 4 ) );
	Put( o, r.tableReg ); Put( o, r.cbSize ); Put( o, r.cbBinding );
	Put( o, (uint32_t)r.uniforms.size() ); for ( auto &u : r.uniforms ) { Put( o, u.name ); Put( o, u.offset ); Put( o, u.size ); Put( o, u.count ); Put( o, u.glType ); }
	Put( o, (uint32_t)r.blocks.size() ); for ( auto &b : r.blocks ) { Put( o, b.name ); Put( o, b.binding ); Put( o, b.size ); }
	Put( o, (uint32_t)r.samplers.size() ); for ( auto &t : r.samplers ) { Put( o, t.name ); Put( o, t.binding ); Put( o, t.glType ); }
	for ( auto *l : { &r.ins, &r.outs } ) { Put( o, (uint32_t)l->size() ); for ( auto &x : *l ) Put( o, x ); }
	Put( o, (uint32_t)r.inLocs.size() ); for ( int x : r.inLocs ) Put( o, x );
	return o;
}
static bool Unpack( const std::string &in, RsShader &r )
{
	Reader d = { in.data(), in.data() + in.size() };
	std::string s;
	d.get( s ); r.code.assign( s.begin(), s.end() );
	d.get( s ); r.regs.resize( s.size() / 4 ); memcpy( r.regs.data(), s.data(), r.regs.size() * 4 );
	d.get( r.tableReg ); d.get( r.cbSize ); d.get( r.cbBinding );
	for ( uint32_t k = d.n(); d.ok && k; k-- ) { RsUniform u; d.get( u.name ); d.get( u.offset ); d.get( u.size ); d.get( u.count ); d.get( u.glType ); r.uniforms.push_back( u ); }
	for ( uint32_t k = d.n(); d.ok && k; k-- ) { RsBlock b; d.get( b.name ); d.get( b.binding ); d.get( b.size ); r.blocks.push_back( b ); }
	for ( uint32_t k = d.n(); d.ok && k; k-- ) { RsSampler t; d.get( t.name ); d.get( t.binding ); d.get( t.glType ); r.samplers.push_back( t ); }
	for ( auto *l : { &r.ins, &r.outs } ) for ( uint32_t k = d.n(); d.ok && k; k-- ) { std::string x; d.get( x ); l->push_back( x ); }
	for ( uint32_t k = d.n(); d.ok && k; k-- ) { int x; d.get( x ); r.inLocs.push_back( x ); }
	return d.ok && d.p == d.e && !r.code.empty();
}
static std::pair<uint64_t, uint64_t> ShaderKey( const std::string &src, bool vertex, uint32_t hi )
{
	uint64_t a = 14695981039346656037ull, b = 0x9E3779B97F4A7C15ull;
	auto add = [&]( const char *p, size_t n ) { for ( size_t i = 0; i < n; i++ ) { a = ( a ^ (uint8_t)p[i] ) * 1099511628211ull; b = ( b ^ (uint8_t)p[i] ) * 0xD6E8FEB86659FD93ull; b ^= b >> 29; } };
	const uint32_t head[2] = { vertex ? 1u : 0u, hi };
	add( (const char *)head, 8 ); add( RS_COMPILER_VERSION, strlen( RS_COMPILER_VERSION ) );
	// 0.11.2 исправила только шейдеры с несколькими цветами: остальные из сохранённых годятся
	if ( !vertex && ( src.find( "location = 1) out" ) != src.npos || src.find( "location=1) out" ) != src.npos ) ) add( "mrt", 3 ); add( src.data(), src.size() );
	return { a, b };
}
static void CacheRead()
{
	s_cacheRead = true;
	static const char path[] = "/data/rostation/shaders.bin";
	std::string all;
	if ( FILE *f = fopen( path, "rb" ) )
	{
		static char part[65536];
		for ( size_t n; all.size() < ( 64u << 20 ) && ( n = fread( part, 1, sizeof( part ), f ) ) > 0; ) all.append( part, n );
		fclose( f );
	}
	size_t at = 0;
	while ( at + 24 <= all.size() && !memcmp( &all[at], "RSS1", 4 ) )
	{
		uint64_t k[2]; uint32_t n;
		memcpy( k, &all[at + 4], 16 ); memcpy( &n, &all[at + 20], 4 );
		if ( n > all.size() - at - 24 ) break;
		s_shaderCache[{ k[0], k[1] }] = all.substr( at + 24, n );
		at += 24 + n;
	}
	// после повреждённого места ничего не дописать так, чтобы оно читалось: начинаем файл заново
	s_cacheFile = fopen( path, at == all.size() && all.size() < ( 48u << 20 ) ? "ab" : "wb" );
	ps4glLog( "ps4gl: %zu compiled shaders on disk", s_shaderCache.size() );
}
// Строка для журнала о работе драйвера с прошлого вызова.
static int s_texStat[4];
static void TexCount()
{
	int n[4] = {};
	for ( auto &t : s_textures ) if ( t.second->mem ) { const int m = t.second->w > t.second->h ? t.second->w : t.second->h; n[m <= 64 ? 0 : m <= 256 ? 1 : m <= 1024 ? 2 : 3]++; }
	memcpy( s_texStat, n, sizeof( n ) );
}
extern "C" void ps4glReport( char *out, int cap )
{
	// текстуры по большей стороне: до 64, до 256, до 1024, больше. Список меняет только поток рисования, поэтому числа — из него
	snprintf( out, cap, "%d shaders compiled in %llu ms, %d from disk; textures up to 64: %d, 256: %d, 1024: %d, larger: %d; video memory %llu MiB", s_shaderStat.built, (unsigned long long)s_shaderStat.us / 1000, s_shaderStat.cached,
	          s_texStat[0], s_texStat[1], s_texStat[2], s_texStat[3], (unsigned long long)( s_gpuUsed >> 20 ) );
	const size_t at = strlen( out );
	if ( at < (size_t)cap ) snprintf( out + at, cap - at, "; %u draws, %u instanced, %llu K command words, waited %llu ms, copied %u buffers, %llu MiB, changed %u in place", s_perf.draws, s_perf.instanced,
	          (unsigned long long)s_perf.words >> 10, (unsigned long long)s_perf.wait / 1000, s_perf.copies, (unsigned long long)s_perf.copied >> 20, s_perf.late );
	s_perf = {};
	s_shaderStat = {};
}

extern "C" {

void glActiveTexture( GLenum u )
{
	if ( u < GL_TEXTURE0 || u >= GL_TEXTURE0 + 32 ) { GlError( GL_INVALID_ENUM ); return; }
	s_activeUnit = u - GL_TEXTURE0;
}
void glAttachShader( GLuint prog, GLuint sh )
{
		if ( !s_programs.count( prog ) || !s_shaders.count( sh ) ) return;
	( s_shaders[sh]->type == GL_VERTEX_SHADER ? s_programs[prog]->vs : s_programs[prog]->ps ) = sh;
}
void glBeginQuery( GLenum, GLuint ) { }
void glBindAttribLocation( GLuint prog, GLuint index, const GLchar *name )
{
		if ( s_programs.count( prog ) && name ) s_programs[prog]->attribLoc[name] = index;
}
void glBindBuffer( GLenum target, GLuint b )
{
	if ( !BufferTargetOk( target ) ) { GlError( GL_INVALID_ENUM ); return; }
	s_boundBuffer[BufferSlot( target )] = b;
}
void glBindBufferRange( GLenum target, GLuint i, GLuint b, GLintptr off, GLsizeiptr size )
{
	if ( target != 0x8A11 ) { GlError( GL_INVALID_ENUM ); return; }				// UNIFORM_BUFFER
	if ( i >= 64 || off < 0 || size < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	glBindBuffer( target, b );
	s_uniformBuffers[i] = { b, (size_t)off, (size_t)size };
}
void glBindBufferBase( GLenum target, GLuint i, GLuint b ) { glBindBufferRange( target, i, b, 0, 0 ); }
GLuint glGetUniformBlockIndex( GLuint prog, const GLchar *name )
{
	if ( name && s_programs.count( prog ) )
		for ( size_t i = 0; i < s_programs[prog]->blocks.size(); i++ ) if ( s_programs[prog]->blocks[i].name == name ) return (GLuint)i;
	return 0xFFFFFFFFu;															// INVALID_INDEX
}
void glUniformBlockBinding( GLuint prog, GLuint i, GLuint slot )
{
	if ( !s_programs.count( prog ) || i >= s_programs[prog]->blocks.size() || slot >= 64 ) { GlError( GL_INVALID_VALUE ); return; }
	s_programs[prog]->blocks[i].slot = (int)slot;
}
void glGetActiveUniformBlockiv( GLuint prog, GLuint i, GLenum p, GLint *v )
{
	if ( !v || !s_programs.count( prog ) || i >= s_programs[prog]->blocks.size() ) { GlError( GL_INVALID_VALUE ); return; }
	const Program::Block &b = s_programs[prog]->blocks[i];
	switch ( p )
	{
	case 0x8A3F: *v = b.slot; return;											// UNIFORM_BLOCK_BINDING
	case 0x8A40: *v = b.size; return;											// DATA_SIZE
	case 0x8A41: *v = (GLint)b.name.size() + 1; return;							// NAME_LENGTH
	case 0x8A44: *v = b.inVs; return; case 0x8A46: *v = b.inPs; return;			// REFERENCED_BY_VERTEX/FRAGMENT_SHADER
	default: *v = 0; return;													// членов блока драйвер не перечисляет
	}
}
void glGetActiveUniformBlockName( GLuint prog, GLuint i, GLsizei cap, GLsizei *len, GLchar *name )
{
	if ( !s_programs.count( prog ) || i >= s_programs[prog]->blocks.size() || cap < 1 || !name ) { GlError( GL_INVALID_VALUE ); return; }
	const int n = snprintf( name, cap, "%s", s_programs[prog]->blocks[i].name.c_str() );
	if ( len ) *len = n < cap ? n : cap - 1;
}
void glBindFramebuffer( GLenum target, GLuint fb )
{
	if ( target != GL_FRAMEBUFFER && target != 0x8CA9 && target != 0x8CA8 ) { GlError( GL_INVALID_ENUM ); return; }
		if ( ( target == GL_FRAMEBUFFER || target == 0x8CA9 ) && s_drawFbo != fb ) s_fbChanged = true;
	if ( target == GL_FRAMEBUFFER || target == 0x8CA9 ) s_drawFbo = fb;		// DRAW
	if ( target == GL_FRAMEBUFFER || target == 0x8CA8 ) s_readFbo = fb;		// READ
}
void glBindRenderbuffer( GLenum, GLuint rb ) { s_boundRb = rb; }
void glBindSampler( GLuint unit, GLuint smp ) { s_boundSampler[unit & 31] = smp; }
void glBindTexture( GLenum target, GLuint tex )
{
	const int k = KindOf( target );
	if ( k < 0 ) { GlError( GL_INVALID_ENUM ); return; }
	Texture *t = TexOf( tex );
	if ( tex && !t ) { t = s_textures[tex] = new Texture(); t->kind = k; }
	if ( t && t->kind != k ) { GlError( GL_INVALID_OPERATION ); return; }
	s_bound[k][s_activeUnit & 31] = tex;
}
void glBindVertexArray( GLuint id )
{
	if ( id && !s_vaos.count( id ) ) { GlError( GL_INVALID_OPERATION ); return; }
	Vao &cur = s_vaos[id];
	cur.used = true;
	if ( id == s_curVao ) return;
	Vao &old = s_vaos[s_curVao];
	for ( int i = 0; i < 16; i++ ) { old.attr[i] = s_attr[i]; s_attr[i] = cur.attr[i]; }
	old.elements = s_boundBuffer[1];
	s_boundBuffer[1] = cur.elements;
	s_curVao = id;
}
void glBlendColor( GLfloat r, GLfloat g, GLfloat b, GLfloat a ) { s_blendColor[0] = r; s_blendColor[1] = g; s_blendColor[2] = b; s_blendColor[3] = a; }
void glBlendEquation( GLenum e ) { s_blendEq = s_blendEqA = e; }
void glBlendFunc( GLenum src, GLenum dst ) { s_blendSrc = s_blendSrcA = src; s_blendDst = s_blendDstA = dst; }
void glBlitFramebuffer( GLint sx0, GLint sy0, GLint sx1, GLint sy1, GLint dx0, GLint dy0, GLint dx1, GLint dy1, GLbitfield mask, GLenum filter )
{
		if ( !( mask & GL_COLOR_BUFFER_BIT ) ) return;
	DoBlit( sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, filter );
	if ( s_drawFbo == 0 ) s_frameDrawsFb0++;
}
void glBufferData( GLenum target, GLsizeiptr size, const void *data, GLenum )
{
		if ( !BufferTargetOk( target ) ) { GlError( GL_INVALID_ENUM ); return; }
	if ( size < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	Buffer *b = FindBuffer( s_boundBuffer[BufferSlot( target )] );
	if ( !b ) { GlError( GL_INVALID_OPERATION ); return; }
	s_mapped.erase( b );
	// всегда новая память: так делает и настоящий драйвер («осиротить» старую)
	BufferRealloc( b, (size_t)size, false );
	if ( data && b->data ) memcpy( b->data, data, size );
}
void glBufferSubData( GLenum target, GLintptr off, GLsizeiptr size, const void *data )
{
	if ( !BufferTargetOk( target ) ) { GlError( GL_INVALID_ENUM ); return; }
	Buffer *b = FindBuffer( s_boundBuffer[BufferSlot( target )] );
	if ( !b || !b->data ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( off < 0 || size < 0 || (size_t)( off + size ) > b->size ) { GlError( GL_INVALID_VALUE ); return; }
	if ( data ) BufferWrite( b, (size_t)off, (size_t)size, data );
}
GLenum glCheckFramebufferStatus( GLenum target )
{
	Target t;
	return GetTarget( target == 0x8CA8 ? s_readFbo : s_drawFbo, t ) ? GL_FRAMEBUFFER_COMPLETE : 0x8CD6;	// READ_FRAMEBUFFER, INCOMPLETE_ATTACHMENT
}
// RoStation: типы известны у шейдеров, собранных на консоли
void glGetActiveUniform( GLuint prog, GLuint i, GLsizei cap, GLsizei *len, GLint *size, GLenum *type, GLchar *name )
{
	Program *p = s_programs.count( prog ) ? s_programs[prog] : NULL;
	if ( !p || i >= p->uniforms.size() ) { GlError( GL_INVALID_VALUE ); return; }
	const ProgUniform &u = p->uniforms[i];
	std::string n = u.count > 1 ? u.name + "[0]" : u.name;
	if ( size ) *size = u.count;
	if ( type ) *type = (GLenum)u.glType;
	int w = 0;
	if ( name && cap > 0 ) { w = snprintf( name, cap, "%s", n.c_str() ); if ( w >= cap ) w = cap - 1; }
	if ( len ) *len = w;
}
void glClear( GLbitfield mask )
{
		DoClear( mask );
}
void glClearColor( GLfloat r, GLfloat g, GLfloat b, GLfloat a ) { s_clearColor[0] = r; s_clearColor[1] = g; s_clearColor[2] = b; s_clearColor[3] = a; }
void glClearDepthf( GLfloat d ) { s_clearDepth = d; }
void glClearStencil( GLint v ) { s_clearStencil = v; }
void glColorMask( GLboolean r, GLboolean g, GLboolean b, GLboolean a ) { s_colorMask[0] = r; s_colorMask[1] = g; s_colorMask[2] = b; s_colorMask[3] = a; }
// RoStation: GLSL ES 3.00 -> код видеокарты на самой консоли (native/glsl_compiler.cpp)
void glCompileShader( GLuint id )
{
	if ( !s_shaders.count( id ) ) { GlError( GL_INVALID_VALUE ); return; }
	Shader *sh = s_shaders[id];
	sh->valid = false;
	// таблицы ресурсов передаются 32-битным адресом: старшая половина у всего пула одна
	const uint32_t hi = (uint32_t)( (uintptr_t)s_upload[0] >> 32 );
	if ( (uint32_t)( ( (uintptr_t)s_upload[0] + UPLOAD_BYTES - 1 ) >> 32 ) != hi || (uint32_t)( (uintptr_t)s_upload[1] >> 32 ) != hi ||
	     (uint32_t)( ( (uintptr_t)s_upload[1] + UPLOAD_BYTES - 1 ) >> 32 ) != hi )
	{
		sh->log = "resource tables cross a 4 GiB boundary";
		return;
	}
	RsShader rs;
	const bool vertex = sh->type == GL_VERTEX_SHADER;
	if ( !s_cacheRead ) CacheRead();
	const auto key = ShaderKey( sh->source, vertex, hi );
	auto known = s_shaderCache.find( key );
	bool ok = known != s_shaderCache.end() && Unpack( known->second, rs );
	if ( ok ) s_shaderStat.cached++;
	else
	{
		rs = RsShader();
		const uint64_t t0 = sceKernelGetProcessTime();
		struct Job { bool vertex, ok; const char *src; uint32_t hi; RsShader *rs; } job = { vertex, false, sh->source.c_str(), hi, &rs };
		// компилятору нужен большой стек, а вызвать нас могут из любого потока
		pthread_attr_t at; pthread_t th;
		pthread_attr_init( &at ); pthread_attr_setstacksize( &at, 8 << 20 );
		const int e = pthread_create( &th, &at, []( void *p ) -> void * { Job *j = (Job *)p; j->ok = RsCompileGlsl( j->vertex, j->src, j->hi, *j->rs ); return NULL; }, &job );
		pthread_attr_destroy( &at );
		if ( e ) { sh->log = "no thread for the shader compiler"; return; }
		pthread_join( th, NULL );
		ok = job.ok;
		s_shaderStat.built++; s_shaderStat.us += sceKernelGetProcessTime() - t0;
		if ( ok && s_cacheFile )
		{
			const std::string data = Pack( rs );
			const uint32_t n = (uint32_t)data.size();
			fwrite( "RSS1", 1, 4, s_cacheFile ); fwrite( &key.first, 1, 8, s_cacheFile ); fwrite( &key.second, 1, 8, s_cacheFile );
			fwrite( &n, 1, 4, s_cacheFile ); fwrite( data.data(), 1, n, s_cacheFile );
			fflush( s_cacheFile );
			s_shaderCache[key] = data;
		}
	}
	if ( ok && rs.samplers.size() > 16 ) { ok = false; rs.log += "more than 16 textures"; }
	if ( ok && rs.regs.size() > 64 ) { ok = false; rs.log += "shader header is too long"; }
	sh->log = rs.log;
	if ( !ok )
	{
		static int s_said;
		if ( s_said++ < 20 ) ps4glLog( "ps4gl: a %s shader of %zu bytes did not compile: %.400s", vertex ? "vertex" : "fragment", sh->source.size(), rs.log.c_str() );
		return;
	}
	if ( sh->code ) GpuFreeLater( sh->code, sh->codeBytes + 256 );
	sh->codeBytes = rs.code.size();
	sh->code = GpuAlloc( sh->codeBytes + 256, 256 );
	if ( !sh->code ) { sh->log = "no video memory"; return; }
	memcpy( sh->code, rs.code.data(), sh->codeBytes );
	sh->hdrDw = (int)rs.regs.size();
	memcpy( sh->hdr, rs.regs.data(), rs.regs.size() * 4 );
	// номер копии (gl_InstanceID) видеокарта кладёт в v3, только если просить все четыре регистра
	if ( vertex ) sh->hdr[4] |= 3u << 24;
	// загрузчик вершин пишет в s[12:15]: шейдеру нужно не меньше 24 SGPR (поле SGPRS, шаг 8)
	if ( vertex && ( sh->hdr[4] >> 6 & 15 ) < 2 ) sh->hdr[4] = ( sh->hdr[4] & ~( 15u << 6 ) ) | 2u << 6;
	sh->slots.clear();
	if ( vertex ) sh->slots = { 0x12u, 0x17u | 2u << 16 };		// загрузчик в s[0:1], таблица вершин в s[2:3]
	sh->tableReg = rs.tableReg;
	sh->cbSize = rs.cbSize; sh->cbBinding = rs.cbBinding;
	sh->elems.clear(); sh->samplers.clear();
	for ( auto &u : rs.uniforms ) sh->elems.push_back( { u.name, u.offset, u.size, u.count, u.glType } );
	for ( auto &t : rs.samplers ) sh->samplers.push_back( { t.name, (int)sh->samplers.size(), t.glType, t.binding } );
	sh->blocks = rs.blocks;
	sh->ins = rs.ins; sh->outs = rs.outs; sh->inLocs = rs.inLocs;
	sh->valid = true;
}
// ---- сжатые текстуры (DXT1/3/5) распаковываем при загрузке в RGBA8:
// в линейной раскладке видеокарта PS4 на BC-форматах зависала (кадр 3, опыт notex)
static inline void Rgb565( uint16_t c, uint8_t *o )
{
	uint32_t r = ( c >> 11 ) & 31, g = ( c >> 5 ) & 63, b = c & 31;
	o[0] = (uint8_t)( ( r << 3 ) | ( r >> 2 ) ); o[1] = (uint8_t)( ( g << 2 ) | ( g >> 4 ) ); o[2] = (uint8_t)( ( b << 3 ) | ( b >> 2 ) );
}
// цвет блока BC1/BC2/BC3: 8 байт -> 16 пикселей RGBA (альфа ставится 255 или 0 у «дырки» BC1)
static void DecodeColorBlock( const uint8_t *b, uint8_t out[16][4], bool bc1 )
{
	uint16_t c0 = (uint16_t)( b[0] | ( b[1] << 8 ) ), c1 = (uint16_t)( b[2] | ( b[3] << 8 ) );
	uint8_t pal[4][4];
	Rgb565( c0, pal[0] ); Rgb565( c1, pal[1] );
	pal[0][3] = pal[1][3] = 255;
	if ( !bc1 || c0 > c1 )
	{
		for ( int k = 0; k < 3; k++ )
		{
			pal[2][k] = (uint8_t)( ( 2 * pal[0][k] + pal[1][k] ) / 3 );
			pal[3][k] = (uint8_t)( ( pal[0][k] + 2 * pal[1][k] ) / 3 );
		}
		pal[2][3] = pal[3][3] = 255;
	}
	else
	{
		for ( int k = 0; k < 3; k++ ) { pal[2][k] = (uint8_t)( ( pal[0][k] + pal[1][k] ) / 2 ); pal[3][k] = 0; }
		pal[2][3] = 255; pal[3][3] = 0;
	}
	uint32_t bits = (uint32_t)b[4] | ( (uint32_t)b[5] << 8 ) | ( (uint32_t)b[6] << 16 ) | ( (uint32_t)b[7] << 24 );
	for ( int i = 0; i < 16; i++ ) memcpy( out[i], pal[( bits >> ( 2 * i ) ) & 3], 4 );
}
// ETC2: на PS4 нет таких текстур, поэтому тоже распаковываем (third_party/etcdec)
#define ETCDEC_STATIC
#define ETCDEC_IMPLEMENTATION
#include "../../etcdec/etcdec.h"
static int BlockBytes( int kind ) { return kind == 1 || kind == 4 || kind == 5 ? 8 : 16; }
static void DecodeBlock( int kind, const uint8_t *b, uint8_t out[16][4] )
{
	if ( kind == 4 ) { etcdec_etc_rgb( b, out, 16 ); return; }
	if ( kind == 5 ) { etcdec_etc_rgb_a1( b, out, 16 ); return; }
	if ( kind == 6 ) { etcdec_eac_rgba( b, out, 16 ); return; }
	if ( kind == 1 ) { DecodeColorBlock( b, out, true ); return; }
	DecodeColorBlock( b + 8, out, false );
	if ( kind == 2 )
	{
		for ( int i = 0; i < 16; i++ ) { uint32_t a = ( b[i / 2] >> ( 4 * ( i & 1 ) ) ) & 15; out[i][3] = (uint8_t)( a * 17 ); }
		return;
	}
	uint8_t a[8];
	a[0] = b[0]; a[1] = b[1];
	if ( a[0] > a[1] ) for ( int k = 1; k < 7; k++ ) a[k + 1] = (uint8_t)( ( ( 7 - k ) * a[0] + k * a[1] ) / 7 );
	else { for ( int k = 1; k < 5; k++ ) a[k + 1] = (uint8_t)( ( ( 5 - k ) * a[0] + k * a[1] ) / 5 ); a[6] = 0; a[7] = 255; }
	uint64_t bits = 0;
	for ( int k = 0; k < 6; k++ ) bits |= (uint64_t)b[2 + k] << ( 8 * k );
	for ( int i = 0; i < 16; i++ ) out[i][3] = a[( bits >> ( 3 * i ) ) & 7];
}
static int CompressedKind( GLenum ifmt );
static GLenum Unpacked( GLenum c ) { return ( c >= 0x8C4C && c <= 0x8C4F ) || c == 0x9275 || c == 0x9277 || c == 0x9279 ? 0x8C43 : 0x8058; }	// sRGB или обычный RGBA8
static size_t CompressedBytes( GLenum ifmt, int w, int h ) { return (size_t)( ( w + 3 ) / 4 ) * ( ( h + 3 ) / 4 ) * BlockBytes( CompressedKind( ifmt ) ); }
// цепочка уровней для изменяемой текстуры, у которой её ещё нет; уровень 0 сохраняется
static bool TexGrow( Texture *t )
{
	if ( t->levels > 1 || t->depth || t->fixedSize || !t->mem ) return t->levels > 1;
	const int full = FullChain( t->w, t->h, t->deep );
	if ( full < 2 ) return false;
	if ( t->usedFrame >= s_frameNo - 1 && CmdRoom( 1024 ) ) SubmitAndWait();	// уровень 0 могла ещё не дорисовать видеокарта
	Texture old = *t;
	t->mem = NULL;
	if ( !TexAlloc( t, old.w, old.h, old.layers, old.deep, full ) ) { *t = old; return false; }
	for ( int z = 0; z < t->Slices( 0 ); z++ )
		for ( int y = 0; y < t->h; y++ )
			memcpy( (uint8_t *)t->mem + t->At( 0, z ) + (size_t)y * t->mipPitch[0] * t->bpe, (uint8_t *)old.mem + old.At( 0, z ) + (size_t)y * old.mipPitch[0] * t->bpe, (size_t)t->w * t->bpe );
	GpuFreeLater( old.mem, old.bytes );
	return true;
}
static int CompressedKind( GLenum ifmt )
{
	switch ( ifmt )
	{
	case 0x83F0: case 0x83F1: case 0x8C4C: case 0x8C4D: return 1;		// DXT1
	case 0x83F2: case 0x8C4E: return 2;									// DXT3
	case 0x83F3: case 0x8C4F: return 3;									// DXT5
	case 0x8D64: case 0x9274: case 0x9275: return 4;					// ETC1, RGB8_ETC2
	case 0x9276: case 0x9277: return 5;									// RGB8_PUNCHTHROUGH_ALPHA1_ETC2
	case 0x9278: case 0x9279: return 6;									// RGBA8_ETC2_EAC
	}
	static int s_said;
	if ( s_said++ < 5 ) ps4glLog( "ps4gl: compressed format %x is not supported", ifmt );
	return 0;															// RoStation: ETC и ASTC не распаковываются
}
// распаковать прямоугольник блоков в текстуру RGBA8 (x0, y0 — в пикселях, кратны 4)
static void DecodeInto( Texture *t, int kind, int x0, int y0, int w, int h, const uint8_t *src, size_t size, int level = 0, int slice = 0 )
{
	if ( level < 0 || level >= t->levels ) return;
	if ( slice < 0 || slice >= t->Slices( level ) ) return;
	uint8_t *dstBase = (uint8_t *)t->mem + t->At( level, slice );
	int dPitch = t->mipPitch[level], dW = t->mipW[level], dH = t->mipH[level];
	int bw = ( w + 3 ) / 4, bh = ( h + 3 ) / 4, bb = BlockBytes( kind );
	std::vector<uint8_t> rows( (size_t)bw * 4 * 4 * 4 );
	TexWriter out( t );
	for ( int by = 0; by < bh; by++ )
	{
		if ( (size_t)( by + 1 ) * bw * bb > size ) break;
		for ( int bx = 0; bx < bw; bx++ )
		{
			uint8_t px[16][4];
			DecodeBlock( kind, src + ( (size_t)by * bw + bx ) * bb, px );
			for ( int yy = 0; yy < 4; yy++ ) memcpy( &rows[( (size_t)yy * bw * 4 + bx * 4 ) * 4], px[yy * 4], 16 );
		}
		for ( int yy = 0; yy < 4; yy++ )
		{
			int y = y0 + by * 4 + yy;
			if ( y >= dH ) break;
			int cw = w;
			if ( x0 + cw > dW ) cw = dW - x0;
			if ( cw <= 0 ) break;
			memcpy( out.Row( dstBase + ( (size_t)y * dPitch + x0 ) * 4, (size_t)cw * 4 ), &rows[(size_t)yy * bw * 4 * 4], (size_t)cw * 4 );
		}
	}
}
// Место под уровень: у уровня 0 память выделяется заново, остальные должны подойти к нему.
static bool TexLevel( Texture *t, int level, int w, int h, int layers, int deep )
{
	if ( t->fixedSize ) { GlError( GL_INVALID_OPERATION ); return false; }
	if ( level == 0 ) return TexAlloc( t, w, h, layers, deep );
	if ( !t->mem ) return false;
	if ( level >= t->levels && !TexGrow( t ) ) return false;
	return level < t->levels && w == t->mipW[level] && h == t->mipH[level] && ( t->kind != TEX_3D || deep == t->mipD[level] );
}
static void CompressedLevel( GLenum target, GLint level, GLenum ifmt, GLsizei w, GLsizei h, GLsizei d, GLsizei size, const void *data )
{
	int face = 0;
	const int k = KindOf( target, &face ), kind = CompressedKind( ifmt );
	Texture *t = BoundTex( target );
	if ( !kind ) { GlError( GL_INVALID_ENUM ); return; }
	if ( !t || level < 0 || w <= 0 || h <= 0 ) return;
	if ( level == 0 ) TexSizedFormat( t, Unpacked( ifmt ) );
	if ( !TexLevel( t, level, w, h, k == TEX_CUBE ? 6 : k == TEX_ARRAY ? d : 1, k == TEX_3D ? d : 1 ) ) return;
	const uint8_t *src = UnpackSource( data );
	if ( !src ) return;
	const size_t one = CompressedBytes( ifmt, w, h );
	for ( int z = 0; z < d && one * ( z + 1 ) <= (size_t)size; z++ ) DecodeInto( t, kind, 0, 0, w, h, src + one * z, one, level, face + z );
	t->filled |= 1u << level;
}
void glCompressedTexImage2D( GLenum target, GLint level, GLenum ifmt, GLsizei w, GLsizei h, GLint, GLsizei size, const void *data ) { CompressedLevel( target, level, ifmt, w, h, 1, size, data ); }
void glCompressedTexImage3D( GLenum target, GLint level, GLenum ifmt, GLsizei w, GLsizei h, GLsizei d, GLint, GLsizei size, const void *data ) { CompressedLevel( target, level, ifmt, w, h, d, size, data ); }
// RoStation
void glCompressedTexSubImage2D( GLenum target, GLint level, GLint x, GLint y, GLsizei w, GLsizei h, GLenum ifmt, GLsizei size, const void *data )
{
	int face = 0;
	KindOf( target, &face );
	const int kind = CompressedKind( ifmt );
	if ( !kind ) { GlError( GL_INVALID_ENUM ); return; }
	Texture *t = BoundTex( target );
	if ( !t || !t->mem || t->dfmt != 10 || t->block != 1 || t->depth ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( level < 0 || x < 0 || y < 0 || w < 0 || h < 0 || size != ( w + 3 ) / 4 * ( ( h + 3 ) / 4 ) * BlockBytes( kind ) ) { GlError( GL_INVALID_VALUE ); return; }
	if ( level >= t->levels ) return;								// таких мелких уровней здесь нет
	const int lw = t->mipW[level], lh = t->mipH[level];
	if ( x + w > lw || y + h > lh ) { GlError( GL_INVALID_VALUE ); return; }
	if ( ( x | y ) & 3 || ( w & 3 && x + w != lw ) || ( h & 3 && y + h != lh ) ) { GlError( GL_INVALID_OPERATION ); return; }
	const uint8_t *src = UnpackSource( data );
	if ( !src ) return;
	DecodeInto( t, kind, x, y, w, h, src, (size_t)size, level, face );
	if ( level > 0 && !x && !y && w == lw && h == lh ) t->filled |= 1u << level;
}
void glCompressedTexSubImage3D( GLenum target, GLint level, GLint x, GLint y, GLint z, GLsizei w, GLsizei h, GLsizei d, GLenum ifmt, GLsizei size, const void *data )
{
	const int kind = CompressedKind( ifmt );
	if ( !kind ) { GlError( GL_INVALID_ENUM ); return; }
	Texture *t = BoundTex( target );
	if ( !t || !t->mem || t->dfmt != 10 || t->depth ) { GlError( GL_INVALID_OPERATION ); return; }
	const size_t one = CompressedBytes( ifmt, w, h );
	if ( level < 0 || x < 0 || y < 0 || z < 0 || w < 0 || h < 0 || d < 0 || one * d != (size_t)size || ( x | y ) & 3 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( level >= t->levels ) return;
	if ( x + w > t->mipW[level] || y + h > t->mipH[level] || z + d > t->Slices( level ) ) { GlError( GL_INVALID_VALUE ); return; }
	const uint8_t *src = UnpackSource( data );
	if ( !src ) return;
	for ( int i = 0; i < d; i++ ) DecodeInto( t, kind, x, y, w, h, src + one * i, one, level, z + i );
	t->filled |= 1u << level;
}
// RoStation: копия из цели чтения в текстуру, видеокартой и на своём месте среди рисований.
// Форматы могут быть любыми, у которых есть цель рендера; глубина — только целиком.
void glCopyTexSubImage2D( GLenum target, GLint level, GLint xo, GLint yo, GLint x, GLint y, GLsizei w, GLsizei h )
{
	int face = 0;
	KindOf( target, &face );
	Texture *t = BoundTex( target );
	if ( !t || !t->mem ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( level < 0 || xo < 0 || yo < 0 || w < 0 || h < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( level >= t->levels ) return;
	if ( xo + w > t->mipW[level] || yo + h > t->mipH[level] ) { GlError( GL_INVALID_VALUE ); return; }
	if ( !w || !h ) return;
	Target rt;
	if ( !GetTarget( s_readFbo, rt ) ) { GlError( GL_INVALID_FRAMEBUFFER_OPERATION ); return; }
	if ( !CmdRoom( 1024 ) ) return;
	if ( t->depth )
	{
		if ( !rt.depth || rt.dpitch != t->pitch || rt.drows < t->mipH[0] || rt.w != t->w || rt.h != t->h || x || y || xo || yo || w != t->w || h != t->h || level )
		{
			static int s_said;
			if ( s_said++ < 5 ) ps4glLog( "ps4gl: copying a part of a depth buffer is not supported (%dx%d of %dx%d into %dx%d)", w, h, rt.w, rt.h, t->w, t->h );
			GlError( GL_INVALID_OPERATION );
			return;
		}
		FlushCaches();
		const size_t bytes = (size_t)t->pitch * ( ( t->mipH[0] + 7 ) & ~7 ) * t->bpe;
		for ( size_t o = 0; o < bytes; o += 1024 * 1024 )
		{
			const uint64_t a = (uint64_t)(uintptr_t)rt.depth + o, b = (uint64_t)(uintptr_t)t->mem + o;
			*s_cmd++ = 0xC0055000u; *s_cmd++ = 1u << 31;
			*s_cmd++ = (uint32_t)a; *s_cmd++ = (uint32_t)( a >> 32 ); *s_cmd++ = (uint32_t)b; *s_cmd++ = (uint32_t)( b >> 32 );
			*s_cmd++ = (uint32_t)( bytes - o < 1024 * 1024 ? bytes - o : 1024 * 1024 );
		}
		t->usedFrame = s_frameNo; s_fbChanged = true;
		return;
	}
	// пиксели за краем цели не определены: не трогаем их
	const int aw = rt.w / rt.scale, ah = rt.h / rt.scale;
	if ( x < 0 ) { xo -= x; w += x; x = 0; }
	if ( y < 0 ) { yo -= y; h += y; y = 0; }
	if ( x + w > aw ) w = aw - x;
	if ( y + h > ah ) h = ah - y;
	if ( w <= 0 || h <= 0 ) return;
	Texture src;
	if ( s_readFbo )
	{
		const Fbo &f = s_fbos[s_readFbo];
		if ( f.read >= 0 ) src = Attached( f.color[f.read] );
	}
	else if ( s_pbuffer && s_pbuffer->mem ) src = LevelView( s_pbuffer, 0, 0 );
	else
	{
		src.w = rt.w; src.h = rt.h; src.pitch = rt.pitch; src.rows = rt.rows; src.mem = rt.color;
		src.sel = rt.swap ? SEL_BGRA : SEL_RGBA; src.bgra = rt.swap;
	}
	const Texture to = LevelView( t, level, face );
	if ( !src.mem || !to.mem || !to.cbFormat ) { GlError( GL_INVALID_OPERATION ); return; }
	Target g;
	g.color = to.mem; g.pitch = to.pitch; g.w = to.w; g.h = to.h; g.rows = to.rows;
	g.cbFormat = to.cbFormat; g.cbNumber = to.cbNumber; g.swap = to.bgra ? 1 : 0;
	const int k = rt.scale, y0 = rt.flipY ? rt.h - y * k : y * k, y1 = rt.flipY ? rt.h - ( y + h ) * k : ( y + h ) * k;
	BlitTexture( &src, g, x * k, y0, ( x + w ) * k, y1, xo, yo, xo + w, yo + h, GL_NEAREST );
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );
	s_fbChanged = true;
	t->usedFrame = s_frameNo;
	if ( level > 0 && !xo && !yo && w == t->mipW[level] && h == t->mipH[level] ) t->filled |= 1u << level;
}
void glCopyBufferSubData( GLenum rt, GLenum wt, GLintptr ro, GLintptr wo, GLsizeiptr size )
{
	Buffer *r = FindBuffer( s_boundBuffer[BufferSlot( rt )] ), *w = FindBuffer( s_boundBuffer[BufferSlot( wt )] );
	if ( r && w && r->data && w->data && (size_t)( ro + size ) <= r->size && (size_t)( wo + size ) <= w->size )
	{
		if ( ( BufferBusy( w ) || r->lateFrame >= s_frameNo - 1 ) && size > 0 && CmdRoom( 1024 + (size_t)( size >> 20 ) * 7 ) )
		{
			DmaOpen();
			s_dmaEnd = NULL;
			DmaCopy( (char *)w->data + wo, (char *)r->data + ro, (size_t)size );
			s_dmaEnd = NULL;									// следующий перенос может читать записанное: пусть ждёт
			r->usedFrame = w->usedFrame = w->lateFrame = s_frameNo;
			return;
		}
		BufferBeforeWrite( w );
		if ( w->data ) memmove( (char *)w->data + wo, (char *)r->data + ro, size );
	}
}
GLuint glCreateProgram( void )
{
		GLuint id = NewName();
	s_programs[id] = new Program();
	return id;
}
GLuint glCreateShader( GLenum type )
{
		GLuint id = NewName();
	Shader *sh = new Shader();
	sh->type = type;
	s_shaders[id] = sh;
	return id;
}
static std::vector<GLuint> s_freeBuffers;			// номеров всего 65535: удалённые используются снова
void glDeleteBuffers( GLsizei n, const GLuint *ids )
{
	for ( GLsizei i = 0; i < n; i++ )
	{
		Buffer *b = FindBuffer( ids[i] );
		if ( b ) s_mapped.erase( b );
		if ( b && b->data ) { GpuFreeLater( b->data, b->size ); b->data = NULL; b->size = 0; }
		if ( !ids[i] ) continue;
		// удалённый буфер отвязывается от текущих привязок и от текущего VAO
		for ( GLuint &bound : s_boundBuffer ) if ( bound == ids[i] ) bound = 0;
		for ( Attrib &a : s_attr ) if ( a.buffer == ids[i] ) a.buffer = 0;
		for ( UniformRange &r : s_uniformBuffers ) if ( r.buffer == ids[i] ) r = {};
		if ( b ) s_freeBuffers.push_back( ids[i] );
	}
}
void glDeleteFramebuffers( GLsizei n, const GLuint *ids )
{
	for ( GLsizei i = 0; i < n; i++ )
	{
		if ( !ids[i] ) continue;
		s_fbos.erase( ids[i] );
		if ( s_drawFbo == ids[i] ) { s_drawFbo = 0; s_fbChanged = true; }
		if ( s_readFbo == ids[i] ) s_readFbo = 0;
	}
}
void glDeleteProgram( GLuint id )
{
	auto it = s_programs.find( id );
	if ( it == s_programs.end() ) return;
	delete it->second;
	s_programs.erase( it );
	if ( s_curProgram == id ) s_curProgram = 0;
}
void glDeleteQueries( GLsizei, const GLuint * ) {}
void glDeleteRenderbuffers( GLsizei n, const GLuint *ids )
{
	for ( GLsizei i = 0; i < n; i++ )
	{
		auto it = s_rbs.find( ids[i] );
		if ( it == s_rbs.end() ) continue;
		if ( it->second->mem ) GpuFreeLater( it->second->mem, it->second->bytes );
		delete it->second;
		s_rbs.erase( it );
	}
}
void glDeleteSamplers( GLsizei n, const GLuint *ids )
{
	for ( GLsizei i = 0; i < n; i++ )
	{
		s_samplers.erase( ids[i] );
		for ( GLuint &b : s_boundSampler ) if ( ids[i] && b == ids[i] ) b = 0;
	}
}
void glDeleteShader( GLuint id )
{
	// не удаляем, пока на шейдер ссылается хоть одна программа
	for ( auto &pp : s_programs ) if ( pp.second->vs == id || pp.second->ps == id ) return;
	auto it = s_shaders.find( id );
	if ( it == s_shaders.end() ) return;
	ShaderFree( it->second );
	s_shaders.erase( it );
}
void glDeleteTextures( GLsizei n, const GLuint *ids )
{
	for ( GLsizei i = 0; i < n; i++ )
	{
		auto it = s_textures.find( ids[i] );
		if ( it == s_textures.end() ) continue;
		if ( it->second->mem ) GpuFreeLater( it->second->mem, it->second->bytes );
		delete it->second;
		s_textures.erase( it );
		for ( auto &kind : s_bound ) for ( GLuint &b : kind ) if ( b == ids[i] ) b = 0;
	}
}
void glDeleteVertexArrays( GLsizei n, const GLuint *ids )
{
	if ( n < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	for ( GLsizei i = 0; i < n; i++ )
	{
		if ( !ids[i] ) continue;						// объект по умолчанию не удаляется
		if ( ids[i] == s_curVao ) glBindVertexArray( 0 );
		s_vaos.erase( ids[i] );
	}
}
void glDepthFunc( GLenum f ) { s_depthFunc = f; }
void glDepthMask( GLboolean m ) { s_depthMask = m; }
void glDepthRangef( GLfloat n, GLfloat f ) { s_depthNear = n; s_depthFar = f; }
void glDetachShader( GLuint, GLuint ) {}		// связь нужна программе и после glLinkProgram
void glDisable( GLenum cap ) { if ( !CapOk( cap ) ) GlError( GL_INVALID_ENUM ); s_enabled[CapSlot( cap )] = GL_FALSE; }
void glDisableVertexAttribArray( GLuint i ) { if ( i < 16 ) s_attr[i].enabled = false; else GlError( GL_INVALID_VALUE ); }
void glDrawArrays( GLenum mode, GLint first, GLsizei count ) { DrawCommon( mode, count, false, 0, NULL, 0, first ); }
void glDrawArraysInstanced( GLenum mode, GLint first, GLsizei count, GLsizei instances ) { DrawCommon( mode, count, false, 0, NULL, 0, first, instances ); }
void glDrawElementsInstanced( GLenum mode, GLsizei count, GLenum type, const void *idx, GLsizei instances ) { DrawCommon( mode, count, true, type, idx, 0, 0, instances ); }
void glDrawBuffers( GLsizei n, const GLenum *bufs )
{
	if ( n < 0 || n > MAX_COLORS || !bufs ) { GlError( GL_INVALID_VALUE ); return; }
	if ( !s_drawFbo ) return;								// у экрана цвет один и включён всегда
	uint8_t mask = 0;
	for ( GLsizei i = 0; i < n; i++ )
	{
		if ( !bufs[i] ) continue;
		if ( bufs[i] != GL_COLOR_ATTACHMENT0 + (GLenum)i ) { GlError( GL_INVALID_OPERATION ); return; }
		mask |= 1u << i;
	}
	s_fbos[s_drawFbo].draw = mask;
}
void glDrawRangeElements( GLenum mode, GLuint, GLuint, GLsizei count, GLenum type, const void *idx ) { DrawCommon( mode, count, true, type, idx, 0, 0 ); }
void glEnable( GLenum cap ) { if ( !CapOk( cap ) ) GlError( GL_INVALID_ENUM ); s_enabled[CapSlot( cap )] = GL_TRUE; }
void glEnableVertexAttribArray( GLuint i ) { if ( i < 16 ) s_attr[i].enabled = true; else GlError( GL_INVALID_VALUE ); }
void glEndQuery( GLenum ) {}
// Команды кадра уходят видеокарте при показе, а очередь на показ — не длиннее одного кадра:
// ограждение из кадра N выполнено, когда начался кадр N + 2 (или после SubmitAndWait).
struct Fence { uint64_t id; int frame; };
static bool FenceReady( const Fence *f ) { return f->id <= s_fenceDone || f->frame <= s_frameNo - 2; }
GLsync glFenceSync( GLenum, GLbitfield ) { return (GLsync)new Fence{ ++s_fenceLast, s_frameNo }; }
void glFinish( void ) { if ( s_video >= 0 && CmdRoom( 1024 ) ) SubmitAndWait(); }
void glFlush( void ) {}
void glFlushMappedBufferRange( GLenum, GLintptr, GLsizeiptr ) {}
static void Attach( GLenum target, GLenum att, const Attachment &a )
{
	const GLuint fb = target == 0x8CA8 ? s_readFbo : s_drawFbo;
	if ( !fb ) { GlError( GL_INVALID_OPERATION ); return; }
	Fbo &f = s_fbos[fb];
	s_fbChanged = true;
	if ( att >= GL_COLOR_ATTACHMENT0 && att < GL_COLOR_ATTACHMENT0 + MAX_COLORS ) f.color[att - GL_COLOR_ATTACHMENT0] = a;
	else if ( att == GL_DEPTH_ATTACHMENT || att == 0x821A ) f.depth = a;		// DEPTH_STENCIL
	else if ( att != 0x8D20 ) GlError( GL_INVALID_ENUM );						// трафарет живёт вместе с глубиной
}
void glFramebufferRenderbuffer( GLenum target, GLenum att, GLenum, GLuint rb ) { Attachment a; a.name = rb; a.rb = true; Attach( target, att, a ); }
void glFramebufferTexture2D( GLenum target, GLenum att, GLenum texTarget, GLuint tex, GLint level )
{
	Attachment a;
	a.name = tex; a.level = level;
	KindOf( texTarget, &a.slice );
	Attach( target, att, a );
}
void glFramebufferTextureLayer( GLenum target, GLenum att, GLuint tex, GLint level, GLint layer )
{
	Attachment a;
	a.name = tex; a.level = level; a.slice = layer;
	Attach( target, att, a );
}
void glFrontFace( GLenum m ) { s_frontFace = m; }
static void GenNames( GLsizei n, GLuint *ids )
{
	if ( n < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	for ( GLsizei i = 0; i < n; i++ ) ids[i] = NewName();
}
static GLuint s_nextBuffer = 1;	// свой счётчик: номер буфера = место в s_buffers
void glGenBuffers( GLsizei n, GLuint *ids )
{
		if ( n < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	for ( GLsizei i = 0; i < n; i++ )
	{
		if ( !s_freeBuffers.empty() ) { ids[i] = s_freeBuffers.back(); s_freeBuffers.pop_back(); continue; }
		if ( s_nextBuffer >= 65536 ) { ps4glLog( "ps4gl: more than 65535 buffers" ); ids[i] = 0; continue; }
		ids[i] = s_nextBuffer++;
	}
}
void glGenFramebuffers( GLsizei n, GLuint *ids ) { GenNames( n, ids ); }
void glGenQueries( GLsizei n, GLuint *ids ) { GenNames( n, ids ); }
void glGenRenderbuffers( GLsizei n, GLuint *ids ) { GenNames( n, ids ); }
void glGenSamplers( GLsizei n, GLuint *ids ) { GenNames( n, ids ); }
void glGenTextures( GLsizei n, GLuint *ids ) { GenNames( n, ids ); }
void glGenVertexArrays( GLsizei n, GLuint *ids )
{
	GenNames( n, ids );
	for ( GLsizei i = 0; i < n; i++ ) s_vaos[ids[i]];
}
void glGetIntegerv( GLenum pname, GLint *v );
void glGetBooleanv( GLenum pname, GLboolean *v ) { GLint i[8] = {}; glGetIntegerv( pname, i ); if ( v ) *v = i[0] ? GL_TRUE : GL_FALSE; }
GLenum glGetError( void ) { GLenum e = s_glError; s_glError = GL_NO_ERROR; return e; }
void glGetFloatv( GLenum pname, GLfloat *v ) { GLint i[8] = {}; glGetIntegerv( pname, i ); if ( v ) *v = (GLfloat)i[0]; }
void glGetFramebufferAttachmentParameteriv( GLenum, GLenum, GLenum, GLint *v ) { if ( v ) *v = 0; }
const GLubyte *glGetString( GLenum name );
const GLubyte *glGetStringi( GLenum name, GLuint i )
{
	static std::vector<std::string> list;
	if ( list.empty() )
	{
		std::string one;
		for ( const char *p = (const char *)glGetString( GL_EXTENSIONS );; p++ )
		{
			if ( *p && *p != ' ' ) { one += *p; continue; }
			if ( !one.empty() ) list.push_back( one );
			one.clear();
			if ( !*p ) break;
		}
	}
	if ( name != GL_EXTENSIONS || i >= list.size() ) { if ( name == GL_NUM_EXTENSIONS_ ) return (const GLubyte *)list.size(); GlError( GL_INVALID_VALUE ); return NULL; }
	return (const GLubyte *)list[i].c_str();
}
void glGetInteger64v( GLenum pname, GLint64 *v ) { GLint i[4] = {}; glGetIntegerv( pname, i ); if ( v ) *v = i[0]; }
void glGetIntegerv( GLenum pname, GLint *v )
{
	if ( !v ) return;
	switch ( pname )
	{
	case 0x84FF: *v = 16; return;											// MAX_TEXTURE_MAX_ANISOTROPY
	case 0x8A2B: case 0x8A2D: *v = 12; return;								// MAX_VERTEX/FRAGMENT_UNIFORM_BLOCKS
	case 0x8A2E: *v = 24; return;											// MAX_COMBINED_UNIFORM_BLOCKS
	case 0x8A2F: *v = 24; return;											// MAX_UNIFORM_BUFFER_BINDINGS
	case 0x8A30: *v = 16384; return;										// MAX_UNIFORM_BLOCK_SIZE
	case 0x8A34: *v = 256; return;											// UNIFORM_BUFFER_OFFSET_ALIGNMENT
	case 0x8B4A: case 0x8B49: *v = 4096; return;							// MAX_VERTEX/FRAGMENT_UNIFORM_COMPONENTS
	case 0x9122: *v = 64; return;											// MAX_VERTEX_OUTPUT_COMPONENTS
	case 0x9125: *v = 60; return;											// MAX_FRAGMENT_INPUT_COMPONENTS
	case 0x8CAA: *v = (GLint)s_readFbo; return;								// READ_FRAMEBUFFER_BINDING
	case GL_RENDERBUFFER_BINDING: *v = (GLint)s_boundRb; return;
	case GL_CURRENT_PROGRAM: *v = (GLint)s_curProgram; return;
	case GL_ACTIVE_TEXTURE: *v = (GLint)( GL_TEXTURE0 + s_activeUnit ); return;
	case GL_TEXTURE_BINDING_2D: *v = (GLint)s_bound[TEX_2D][s_activeUnit & 31]; return;
	case GL_TEXTURE_BINDING_CUBE_MAP: *v = (GLint)s_bound[TEX_CUBE][s_activeUnit & 31]; return;
	case GL_SCISSOR_BOX: memcpy( v, s_scissor, sizeof( s_scissor ) ); return;
	case GL_MAX_VIEWPORT_DIMS: v[0] = v[1] = 8192; return;
	case GL_SUBPIXEL_BITS: *v = 8; return;
	case GL_RED_BITS: case GL_GREEN_BITS: case GL_BLUE_BITS: case GL_ALPHA_BITS: case GL_STENCIL_BITS: *v = 8; return;
	case GL_DEPTH_BITS: *v = 32; return;
	case GL_NUM_COMPRESSED_TEXTURE_FORMATS: *v = 14; return;
	case GL_COMPRESSED_TEXTURE_FORMATS: { static const GLint f[14] = { 0x83F0, 0x83F1, 0x83F2, 0x83F3, 0x8C4C, 0x8C4D, 0x8C4E, 0x8C4F, 0x9274, 0x9275, 0x9276, 0x9277, 0x9278, 0x9279 }; memcpy( v, f, sizeof( f ) ); return; }
	case GL_MAX_TEXTURE_SIZE: case GL_MAX_RENDERBUFFER_SIZE: case GL_MAX_CUBE_MAP_TEXTURE_SIZE: *v = 8192; return;
	case GL_MAX_3D_TEXTURE_SIZE_: *v = 2048; return;
	case GL_MAX_ARRAY_TEXTURE_LAYERS_: *v = 256; return;
	case GL_MAX_VERTEX_ATTRIBS: *v = 16; return;
	case GL_MAX_TEXTURE_IMAGE_UNITS: case GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS: *v = 16; return;
	case GL_MAX_COMBINED_TEXTURE_IMAGE_UNITS: *v = 32; return;
	case GL_MAX_VERTEX_UNIFORM_VECTORS: case GL_MAX_FRAGMENT_UNIFORM_VECTORS: *v = 1024; return;
	case GL_MAX_VARYING_VECTORS: *v = 16; return;
	case GL_MAX_SAMPLES_: *v = 1; return;
	case GL_MAX_DRAW_BUFFERS_: case GL_MAX_COLOR_ATTACHMENTS_: *v = 4; return;
	case GL_MAJOR_VERSION_: *v = 3; return;
	case GL_MINOR_VERSION_: *v = 0; return;
	case GL_FRAMEBUFFER_BINDING_: *v = (GLint)s_drawFbo; return;
	case GL_VIEWPORT: memcpy( v, s_viewport, sizeof( s_viewport ) ); return;
	case GL_NUM_EXTENSIONS_: glGetStringi( GL_EXTENSIONS, 0 ); *v = (GLint)(uintptr_t)glGetStringi( GL_NUM_EXTENSIONS_, 0 ); return;
	case 0x85B5: *v = (GLint)s_curVao; return;				// VERTEX_ARRAY_BINDING
	case GL_ARRAY_BUFFER_BINDING: *v = (GLint)s_boundBuffer[0]; return;
	case GL_ELEMENT_ARRAY_BUFFER_BINDING: *v = (GLint)s_boundBuffer[1]; return;
	case GL_PACK_ALIGNMENT: *v = s_packAlign; return;
	case GL_UNPACK_ALIGNMENT: *v = (GLint)s_unpackAlign; return;
	case GL_IMPLEMENTATION_COLOR_READ_FORMAT: *v = GL_RGBA; return;
	case GL_IMPLEMENTATION_COLOR_READ_TYPE: *v = GL_UNSIGNED_BYTE; return;
	default: *v = 0; return;
	}
}
void glGetProgramInfoLog( GLuint, GLsizei, GLsizei *len, GLchar *log ) { if ( len ) *len = 0; if ( log ) log[0] = 0; }
void glGetProgramiv( GLuint id, GLenum pname, GLint *v )
{
	if ( !v ) return;
	*v = 0;
	if ( pname == GL_LINK_STATUS || pname == GL_VALIDATE_STATUS )
		*v = s_programs.count( id ) && s_programs[id]->linked ? 1 : 0;
	else if ( pname == 0x8A36 /* ACTIVE_UNIFORM_BLOCKS */ && s_programs.count( id ) ) *v = (GLint)s_programs[id]->blocks.size();
	else if ( pname == 0x8B86 /* ACTIVE_UNIFORMS */ && s_programs.count( id ) ) *v = (GLint)s_programs[id]->uniforms.size();
	else if ( pname == 0x8B87 /* ACTIVE_UNIFORM_MAX_LENGTH */ && s_programs.count( id ) )
		for ( auto &u : s_programs[id]->uniforms ) if ( (GLint)u.name.size() + 4 > *v ) *v = (GLint)u.name.size() + 4;	// "[0]" и нуль
}
// Запросы отвечают сразу: «что-то нарисовано». Это безопасный ответ для GL_ANY_SAMPLES_PASSED.
void glGetQueryObjectuiv( GLuint, GLenum, GLuint *v ) { if ( v ) *v = 1; }
void glGetQueryObjectiv( GLuint, GLenum, GLint *v ) { if ( v ) *v = 1; }
void glGetQueryiv( GLenum, GLenum, GLint *v ) { if ( v ) *v = 0; }
void glGetShaderInfoLog( GLuint id, GLsizei cap, GLsizei *len, GLchar *log )
{
	int n = 0;
	if ( log && cap > 0 && s_shaders.count( id ) ) n = snprintf( log, cap, "%s", s_shaders[id]->log.c_str() );
	if ( len ) *len = n >= cap ? cap - 1 : n;
}
void glGetShaderiv( GLuint id, GLenum pname, GLint *v )
{
	if ( !v ) return;
	*v = 0;
	if ( pname == GL_COMPILE_STATUS ) *v = s_shaders.count( id ) && s_shaders[id]->valid ? 1 : 0;
	else if ( pname == GL_INFO_LOG_LENGTH ) *v = s_shaders.count( id ) ? (GLint)s_shaders[id]->log.size() + 1 : 0;
	else if ( pname == GL_SHADER_TYPE ) *v = s_shaders.count( id ) ? (GLint)s_shaders[id]->type : 0;
}
const GLubyte *glGetString( GLenum name )
{
	switch ( name )
	{
	case GL_VENDOR: return (const GLubyte *)"PS4GL_GNM";
	case GL_RENDERER: return (const GLubyte *)"PS4GL_GNM";
	case GL_VERSION: return (const GLubyte *)"OpenGL ES 3.0 PS4GL_GNM";
	case GL_SHADING_LANGUAGE_VERSION: return (const GLubyte *)"OpenGL ES GLSL ES 3.00";
	case GL_EXTENSIONS:
		return (const GLubyte *)"GL_OES_texture_npot GL_EXT_texture_filter_anisotropic GL_EXT_texture_rg GL_OES_rgb8_rgba8 "
		       "GL_OES_depth_texture GL_OES_depth32 GL_OES_fbo_render_mipmap GL_EXT_texture_format_BGRA8888 "
		       "GL_EXT_read_format_bgra GL_OES_texture_float GL_OES_texture_half_float GL_EXT_color_buffer_half_float "
		       "GL_OES_texture_float_linear GL_OES_texture_half_float_linear GL_OES_vertex_half_float GL_OES_element_index_uint "
		       "GL_EXT_texture_compression_dxt1 GL_EXT_texture_compression_dxt3 GL_EXT_texture_compression_dxt5 "
		       "GL_EXT_texture_compression_s3tc GL_EXT_texture_storage GL_OES_standard_derivatives GL_EXT_shader_texture_lod "
		       "GL_EXT_color_buffer_float GL_EXT_draw_instanced GL_OES_vertex_array_object";
	default: return (const GLubyte *)"";
	}
}
GLint glGetUniformLocation( GLuint prog, const GLchar *name )
{
	if ( !name || !s_programs.count( prog ) ) return -1;
	Program *p = s_programs[prog];
	// «имя[индекс]» -> имя и индекс; location = номер * 1024 + индекс
	std::string base = name;
	int idx = 0;
	size_t br = base.find( '[' );
	if ( br != std::string::npos ) { idx = atoi( base.c_str() + br + 1 ); base.resize( br ); }
	for ( size_t i = 0; i < p->uniforms.size(); i++ )
		if ( p->uniforms[i].name == base ) return (GLint)( i * 1024 + ( idx & 1023 ) );
	return -1;
}
GLboolean glIsEnabled( GLenum cap ) { return s_enabled[CapSlot( cap )]; }
GLboolean glIsTexture( GLuint t ) { return t ? GL_TRUE : GL_FALSE; }
GLboolean glIsVertexArray( GLuint id )
{
	auto it = s_vaos.find( id );
	return id && it != s_vaos.end() && it->second.used ? GL_TRUE : GL_FALSE;	// имя становится объектом при первой привязке
}
void glLinkProgram( GLuint id )
{
		if ( !s_programs.count( id ) ) { GlError( GL_INVALID_VALUE ); return; }
	Program *p = s_programs[id];
	if ( !LinkProgram( id, p ) )
	{
		static int s_said;
		if ( s_said++ < 10 ) ps4glLog( "ps4gl: program %u failed to link (VS %u, PS %u)", id, p->vs, p->ps );
	}
}
void *glMapBufferRange( GLenum target, GLintptr off, GLsizeiptr len, GLbitfield access )
{
	Buffer *b = FindBuffer( s_boundBuffer[BufferSlot( target )] );
	if ( !b || !b->data || off < 0 || len < 0 || (size_t)( off + len ) > b->size )
	{
		GlError( GL_INVALID_VALUE );
		static int s_bad;
		if ( s_bad++ < 5 ) ps4glLog( "ps4gl: glMapBufferRange out of range (%u, %lld+%lld)", s_boundBuffer[BufferSlot( target )], (long long)off, (long long)len );
		return NULL;
	}
	// MAP_INVALIDATE_BUFFER_BIT или MAP_INVALIDATE_RANGE_BIT на весь буфер: старое не нужно
	const bool all = access & 0x0008 || ( access & 0x0004 && (size_t)len == b->size );
	if ( access & 0x0001 ) BufferSync( b );				// MAP_READ_BIT
	if ( access & 0x0020 ) return (char *)b->data + off;	// MAP_UNSYNCHRONIZED_BIT: программа отвечает за порядок сама
	if ( all ) { BufferRealloc( b, b->size, false ); return b->data ? (char *)b->data + off : NULL; }
	if ( !( access & 0x0002 ) || !BufferBusy( b ) ) return (char *)b->data + off;
	// буфер нужен рисованиям: отдаём обычную память, на место данные перенесёт видеокарта в glUnmapBuffer
	Mapped &m = s_mapped[b];
	m.off = (size_t)off;
	m.bytes.resize( (size_t)len + 1 );
	if ( !( access & 0x0004 ) )							// старое содержимое должно остаться
	{
		BufferSync( b );
		ReadVideo( m.bytes.data(), (const uint8_t *)b->data + off, (size_t)len );
		s_perf.copied += (size_t)len; s_perf.copies++;
	}
	return m.bytes.data();
}
void glPixelStorei( GLenum p, GLint v )
{
	if ( v < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	switch ( p )
	{
	case 0x0CF2: s_unpackRow = v; return; case 0x0CF3: s_skipRows = v; return; case 0x0CF4: s_skipPixels = v; return;	// UNPACK_ROW_LENGTH, SKIP_ROWS, SKIP_PIXELS
	case 0x806D: s_skipImages = v; return; case 0x806E: s_unpackImage = v; return;										// UNPACK_SKIP_IMAGES, IMAGE_HEIGHT
	}
	if ( p != GL_UNPACK_ALIGNMENT && p != GL_PACK_ALIGNMENT ) return;
	if ( v != 1 && v != 2 && v != 4 && v != 8 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( p == GL_PACK_ALIGNMENT ) s_packAlign = v; else s_unpackAlign = v;
}
void glPolygonOffset( GLfloat factor, GLfloat units ) { s_polyFactor = factor; s_polyUnits = units; }
void glReadBuffer( GLenum b )
{
	if ( !s_readFbo ) return;
	if ( b && ( b < GL_COLOR_ATTACHMENT0 || b >= GL_COLOR_ATTACHMENT0 + MAX_COLORS ) ) { GlError( GL_INVALID_ENUM ); return; }
	s_fbos[s_readFbo].read = b ? (int)( b - GL_COLOR_ATTACHMENT0 ) : -1;
}
void glClearBufferfv( GLenum buffer, GLint i, const GLfloat *v )
{
	if ( buffer == 0x1800 && i >= 0 && i < MAX_COLORS ) { DoClear( GL_COLOR_BUFFER_BIT, i, v ); return; }		// COLOR
	if ( buffer == 0x1801 && i == 0 ) { const float d = s_clearDepth; s_clearDepth = v[0]; DoClear( GL_DEPTH_BUFFER_BIT ); s_clearDepth = d; return; }	// DEPTH
	GlError( GL_INVALID_VALUE );
}
void glClearBufferiv( GLenum buffer, GLint i, const GLint *v )
{
	if ( buffer != 0x1802 || i ) { GlError( GL_INVALID_VALUE ); return; }		// только STENCIL: целых цветов нет
	const int st = s_clearStencil; s_clearStencil = v[0]; DoClear( GL_STENCIL_BUFFER_BIT ); s_clearStencil = st;
}
void glClearBufferfi( GLenum buffer, GLint i, GLfloat depth, GLint stencil )
{
	if ( buffer != 0x84F9 || i ) { GlError( GL_INVALID_VALUE ); return; }		// DEPTH_STENCIL
	const float d = s_clearDepth; const int st = s_clearStencil;
	s_clearDepth = depth; s_clearStencil = stencil;
	DoClear( GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT );
	s_clearDepth = d; s_clearStencil = st;
}
void glInvalidateFramebuffer( GLenum, GLsizei, const GLenum * ) {}			// только подсказка
// Читает цель glBindFramebuffer( GL_READ_FRAMEBUFFER ). Кадр копится до показа, поэтому сначала
// отправляем нарисованное и ждём видеокарту: вызов медленный, для скриншотов и проверок.
void glReadPixels( GLint x, GLint y, GLsizei w, GLsizei h, GLenum fmt, GLenum type, void *px )
{
	if ( w < 0 || h < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( ( fmt != GL_RGBA && fmt != GL_RGB && fmt != 0x80E1 ) || type != GL_UNSIGNED_BYTE ) { GlError( GL_INVALID_ENUM ); return; }
	Target t;
	if ( !GetTarget( s_readFbo, t ) ) { GlError( GL_INVALID_FRAMEBUFFER_OPERATION ); return; }
	if ( s_readFbo )											// glReadBuffer выбирает один из цветов
	{
		const int r = s_fbos[s_readFbo].read;
		if ( r < 0 ) { GlError( GL_INVALID_OPERATION ); return; }
		if ( r > 0 ) { const Target::Extra &e = t.more[r - 1]; t.color = e.mem; t.pitch = e.pitch; t.rows = e.rows; t.cbFormat = e.cbFormat; t.cbNumber = e.cbNumber; t.swap = e.swap; }
		if ( !t.color ) { GlError( GL_INVALID_OPERATION ); return; }
	}
	if ( t.cbFormat != 0xA || t.cbNumber != 0 ) { GlError( GL_INVALID_OPERATION ); return; }	// только 8 бит на канал
	const int comps = fmt == GL_RGB ? 3 : 4;
	const size_t row = ( (size_t)w * comps + s_packAlign - 1 ) / s_packAlign * s_packAlign;
	uint8_t *out = (uint8_t *)px;
	if ( s_boundBuffer[2] )							// PIXEL_PACK_BUFFER: px — смещение в буфере
	{
		Buffer *b = FindBuffer( s_boundBuffer[2] );
		const size_t off = (uintptr_t)px, need = w && h ? row * ( h - 1 ) + (size_t)w * comps : 0;
		if ( !b || !b->data || off + need > b->size ) { GlError( GL_INVALID_OPERATION ); return; }
		BufferBeforeWrite( b );
		out = (uint8_t *)b->data + off;
	}
	if ( !out ) return;
	// пиксели за краем цели не трогаем
	const int s = t.scale, appW = t.w / s, appH = t.h / s;
	const int x0 = x > 0 ? x : 0, y0 = y > 0 ? y : 0;
	const int x1 = (int64_t)x + w < appW ? x + w : appW, y1 = (int64_t)y + h < appH ? y + h : appH;
	if ( x0 >= x1 || y0 >= y1 ) return;
	if ( !CmdRoom( 1024 ) ) return;
	if ( !SubmitAndWait() ) { GlError( GL_OUT_OF_MEMORY ); return; }
	const int n = x1 - x0;
	const size_t srcRow = (size_t)n * s * 4;
	std::vector<uint8_t> line( srcRow * s );		// видеопамять читается медленно: сначала копия строк
	for ( int yy = y0; yy < y1; yy++ )
	{
		// у GL строка 0 внизу; в кадре экрана строка 0 памяти — верх
		const int memY = t.flipY ? appH - 1 - yy : yy;
		for ( int r = 0; r < s; r++ )
			memcpy( &line[srcRow * r], (const uint8_t *)t.color + ( ( (size_t)memY * s + r ) * t.pitch + (size_t)x0 * s ) * 4, srcRow );
		uint8_t *d = out + (size_t)( yy - y ) * row + (size_t)( x0 - x ) * comps;
		for ( int xx = 0; xx < n; xx++, d += comps )
		{
			// при суперсэмплинге — среднее, как на экране
			uint32_t sum[4] = {};
			for ( int r = 0; r < s; r++ )
				for ( int k = 0; k < s; k++ )
				{
					const uint8_t *p = &line[srcRow * r + ( (size_t)xx * s + k ) * 4];
					for ( int j = 0; j < 4; j++ ) sum[j] += p[j];
				}
			const uint32_t div = (uint32_t)( s * s );
			for ( int j = 0; j < 4; j++ ) sum[j] = ( sum[j] + div / 2 ) / div;
			const uint8_t cr = (uint8_t)sum[t.swap ? 2 : 0], cg = (uint8_t)sum[1], cb = (uint8_t)sum[t.swap ? 0 : 2];
			const uint8_t ca = s_readFbo ? (uint8_t)sum[3] : 255;		// у экрана нет альфы
			d[0] = fmt == 0x80E1 ? cb : cr; d[1] = cg; d[2] = fmt == 0x80E1 ? cr : cb;
			if ( comps == 4 ) d[3] = ca;
		}
	}
}
void glRenderbufferStorageMultisample( GLenum, GLsizei, GLenum ifmt, GLsizei w, GLsizei h )
{
		if ( !s_boundRb ) return;
	Texture *&t = s_rbs[s_boundRb];
	if ( !t ) t = new Texture();
	bool depth = ifmt == 0x88F0 || ifmt == 0x81A5 || ifmt == 0x81A6 || ifmt == 0x81A7 || ifmt == 0x8CAC || ifmt == 0x8CAD;
	TexChooseFormat( t, ifmt, depth ? 0x1902 : GL_RGBA, GL_UNSIGNED_BYTE );
	TexAlloc( t, w, h );
}
void glSamplerParameterf( GLuint smp, GLenum p, GLfloat v ) { if ( !SamplerSet( s_samplers[smp], p, v ) ) GlError( GL_INVALID_ENUM ); }
void glSamplerParameterfv( GLuint smp, GLenum p, const GLfloat *v ) { if ( v ) glSamplerParameterf( smp, p, v[0] ); }
void glSamplerParameteri( GLuint smp, GLenum p, GLint v ) { glSamplerParameterf( smp, p, (GLfloat)v ); }
void glScissor( GLint x, GLint y, GLsizei w, GLsizei h )
{
	if ( w < 0 || h < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	s_scissor[0] = x; s_scissor[1] = y; s_scissor[2] = w; s_scissor[3] = h;
}
void glShaderBinary( GLsizei n, const GLuint *ids, GLenum, const void *bin, GLsizei len )
{
		for ( GLsizei i = 0; i < n; i++ )
	{
		if ( !s_shaders.count( ids[i] ) ) { GlError( GL_INVALID_VALUE ); continue; }
		Shader *sh = s_shaders[ids[i]];
		sh->valid = ParseSb( sh, (const uint8_t *)bin, (size_t)len );
		if ( !sh->valid )
		{
			GlError( GL_INVALID_VALUE );
			static int s_said;
			if ( s_said++ < 10 ) ps4glLog( "ps4gl: shader %u: bad binary (%d bytes)", ids[i], (int)len );
		}
	}
}
void glShaderSource( GLuint id, GLsizei n, const GLchar *const *text, const GLint *len )
{
	if ( !s_shaders.count( id ) ) { GlError( GL_INVALID_VALUE ); return; }
	std::string &to = s_shaders[id]->source;
	to.clear();
	for ( GLsizei i = 0; i < n; i++ ) if ( len && len[i] >= 0 ) to.append( text[i], len[i] ); else to.append( text[i] );
}
void glStencilFuncSeparate( GLenum face, GLenum f, GLint ref, GLuint mask )
{
	if ( f < 0x0200 || f > 0x0207 ) { GlError( GL_INVALID_ENUM ); return; }
	for ( int i = 0; i < 2; i++ ) if ( face == 0x0408 || face == ( i ? GL_BACK : GL_FRONT ) ) { s_st[i].func = f; s_st[i].ref = ref; s_st[i].read = mask; }
}
void glStencilFunc( GLenum f, GLint ref, GLuint mask ) { glStencilFuncSeparate( 0x0408, f, ref, mask ); }
void glStencilMaskSeparate( GLenum face, GLuint m ) { for ( int i = 0; i < 2; i++ ) if ( face == 0x0408 || face == ( i ? GL_BACK : GL_FRONT ) ) s_st[i].write = m; }
void glStencilMask( GLuint m ) { glStencilMaskSeparate( 0x0408, m ); }
void glStencilOpSeparate( GLenum face, GLenum fail, GLenum zfail, GLenum pass )
{
	for ( int i = 0; i < 2; i++ ) if ( face == 0x0408 || face == ( i ? GL_BACK : GL_FRONT ) ) { s_st[i].ops[0] = fail; s_st[i].ops[1] = zfail; s_st[i].ops[2] = pass; }
}
void glStencilOp( GLenum fail, GLenum zfail, GLenum pass ) { glStencilOpSeparate( 0x0408, fail, zfail, pass ); }
static void ImageLevel( GLenum target, GLint level, GLint ifmt, GLsizei w, GLsizei h, GLsizei d, GLenum fmt, GLenum type, const void *px )
{
	int face = 0;
	const int k = KindOf( target, &face );
	if ( k < 0 || target == 0x8513 ) { GlError( GL_INVALID_ENUM ); return; }
	if ( level < 0 || w < 0 || h < 0 || d < 0 || w > 8192 || h > 8192 || d > 2048 ) { GlError( GL_INVALID_VALUE ); return; }
	Texture *t = BoundTex( target );
	if ( !t || !w || !h || !d ) return;
	if ( level == 0 && !t->fixedSize ) TexChooseFormat( t, (GLenum)ifmt, fmt, type );
	if ( !TexLevel( t, level, w, h, k == TEX_CUBE ? 6 : k == TEX_ARRAY ? d : 1, k == TEX_3D ? d : 1 ) ) return;
	if ( px || s_boundBuffer[3] ) TexUpload( t, 0, 0, w, h, fmt, type, px, level, face, d );
	t->filled |= 1u << level;
}
void glTexImage2D( GLenum target, GLint level, GLint ifmt, GLsizei w, GLsizei h, GLint, GLenum fmt, GLenum type, const void *px ) { ImageLevel( target, level, ifmt, w, h, 1, fmt, type, px ); }
void glTexImage3D( GLenum target, GLint level, GLint ifmt, GLsizei w, GLsizei h, GLsizei d, GLint, GLenum fmt, GLenum type, const void *px ) { ImageLevel( target, level, ifmt, w, h, d, fmt, type, px ); }
static void Storage( GLenum target, GLsizei levels, GLenum ifmt, GLsizei w, GLsizei h, GLsizei d )
{
	const int k = KindOf( target );
	if ( k < 0 ) { GlError( GL_INVALID_ENUM ); return; }
	if ( levels < 1 || w < 1 || h < 1 || d < 1 || w > 8192 || h > 8192 || d > 2048 ) { GlError( GL_INVALID_VALUE ); return; }
	Texture *t = BoundTex( target );
	if ( !t || t->fixedSize ) { GlError( GL_INVALID_OPERATION ); return; }
	const bool packed = ( ifmt >= 0x83F0 && ifmt <= 0x83F3 ) || ( ifmt >= 0x8C4C && ifmt <= 0x8C4F ) || ( ifmt >= 0x9274 && ifmt <= 0x9279 ) || ifmt == 0x8D64;
	if ( !TexSizedFormat( t, packed ? Unpacked( ifmt ) : ifmt == 0x93A1 ? 0x8058 : ifmt ) )
	{
		static int s_said;
		if ( s_said++ < 5 ) ps4glLog( "ps4gl: glTexStorage: format %x is not supported", ifmt );
		GlError( GL_INVALID_ENUM );
		return;
	}
	if ( ifmt == 0x93A1 ) { t->bgra = true; t->sel = SEL_BGRA; }				// BGRA8_EXT
	if ( !TexAlloc( t, w, h, k == TEX_CUBE ? 6 : k == TEX_ARRAY ? d : 1, k == TEX_3D ? d : 1, levels ) ) return;
	t->fixedSize = true;
	t->filled = ( 1u << t->levels ) - 1;										// все уровни есть сразу
}
void glTexStorage2D( GLenum target, GLsizei levels, GLenum ifmt, GLsizei w, GLsizei h ) { Storage( target, levels, ifmt, w, h, 1 ); }
void glTexStorage3D( GLenum target, GLsizei levels, GLenum ifmt, GLsizei w, GLsizei h, GLsizei d ) { Storage( target, levels, ifmt, w, h, d ); }
void glTexParameterfv( GLenum target, GLenum p, const GLfloat *v ) { if ( v ) glTexParameterf( target, p, v[0] ); }
void glTexParameterf( GLenum target, GLenum p, GLfloat v );
void glTexParameteri( GLenum target, GLenum p, GLint v )
{
	Texture *t = BoundTex( target );
	if ( !t ) return;
	switch ( p )
	{
	case 0x813C: t->baseLevel = v < 0 ? 0 : v; return;			// BASE_LEVEL
	case 0x813D: t->maxLevel = v < 0 ? 0 : v; return;			// MAX_LEVEL
	case 0x8E42: case 0x8E43: case 0x8E44: case 0x8E45:			// SWIZZLE_R..A
	{
		const uint32_t from = v == 0x1903 ? 0 : v == 0x1904 ? 1 : v == 0x1905 ? 2 : 3, at = 3 * ( p - 0x8E42 );
		const uint32_t s = v == 0 ? 0 : v == 1 ? 1 : ( t->bgra ? SEL_BGRA : SEL_RGBA ) >> ( 3 * from ) & 7;
		t->sel = ( t->sel & ~( 7u << at ) ) | s << at;
		return;
	}
	}
	if ( !SamplerSet( *t, p, v ) ) GlError( GL_INVALID_ENUM );
}
static void SubImage( GLenum target, GLint level, GLint x, GLint y, GLint z, GLsizei w, GLsizei h, GLsizei d, GLenum fmt, GLenum type, const void *px )
{
	int face = 0;
	if ( KindOf( target, &face ) < 0 ) { GlError( GL_INVALID_ENUM ); return; }
	Texture *t = BoundTex( target );
	if ( !t || !t->mem ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( level < 0 || x < 0 || y < 0 || z < 0 || w < 0 || h < 0 || d < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	if ( level >= t->levels ) return;
	if ( x + w > t->mipW[level] || y + h > t->mipH[level] || face + z + d > t->Slices( level ) ) { GlError( GL_INVALID_VALUE ); return; }
	TexUpload( t, x, y, w, h, fmt, type, px, level, face + z, d );
	if ( level > 0 && x == 0 && y == 0 && w == t->mipW[level] && h == t->mipH[level] ) t->filled |= 1u << level;
}
void glTexSubImage2D( GLenum target, GLint level, GLint x, GLint y, GLsizei w, GLsizei h, GLenum fmt, GLenum type, const void *px ) { SubImage( target, level, x, y, 0, w, h, 1, fmt, type, px ); }
void glTexSubImage3D( GLenum target, GLint level, GLint x, GLint y, GLint z, GLsizei w, GLsizei h, GLsizei d, GLenum fmt, GLenum type, const void *px ) { SubImage( target, level, x, y, z, w, h, d, fmt, type, px ); }
void glUniform1f( GLint loc, GLfloat v ) { UniformWrite( loc, &v, 4, false, 0 ); }
void glUniform1i( GLint loc, GLint v ) { UniformWrite( loc, &v, 4, true, v ); }
void glUniform4fv( GLint loc, GLsizei count, const GLfloat *v ) { if ( v && count > 0 ) UniformWrite( loc, v, (size_t)count * 16, false, 0 ); }
GLboolean glUnmapBuffer( GLenum target )
{
	Buffer *b = FindBuffer( s_boundBuffer[BufferSlot( target )] );
	const auto m = s_mapped.find( b );
	if ( m == s_mapped.end() ) return GL_TRUE;
	if ( b->data && m->second.off + m->second.bytes.size() - 1 <= b->size ) BufferWrite( b, m->second.off, m->second.bytes.size() - 1, m->second.bytes.data() );
	s_mapped.erase( m );
	return GL_TRUE;
}
void glUseProgram( GLuint id )
{
	if ( id && !s_programs.count( id ) ) { GlError( GL_INVALID_VALUE ); return; }
	if ( id && !s_programs[id]->linked ) { GlError( GL_INVALID_OPERATION ); return; }
	s_curProgram = id;
}
void glVertexAttribPointer( GLuint i, GLint size, GLenum type, GLboolean norm, GLsizei stride, const void *ptr )
{
		if ( i >= 16 || stride < 0 || ( ( size < 1 || size > 4 ) && size != 0x80E1 ) ) { GlError( GL_INVALID_VALUE ); return; }
	Attrib &a = s_attr[i];
	a.size = size; a.type = type; a.norm = norm; a.stride = stride;
	a.buffer = s_boundBuffer[0]; a.offset = (uintptr_t)ptr;
}
void glViewport( GLint x, GLint y, GLsizei w, GLsizei h )
{
	if ( w < 0 || h < 0 ) { GlError( GL_INVALID_VALUE ); return; }
	s_viewport[0] = x; s_viewport[1] = y; s_viewport[2] = w; s_viewport[3] = h;
}
void glWaitSync( GLsync, GLbitfield, GLuint64 ) {}			// видеокарта выполняет команды по порядку
void glDeleteSync( GLsync f ) { delete (Fence *)f; }
GLenum glClientWaitSync( GLsync sync, GLbitfield, GLuint64 timeout )
{
	const Fence *f = (const Fence *)sync;
	if ( !f ) { GlError( GL_INVALID_VALUE ); return 0x911D; }				// WAIT_FAILED
	if ( FenceReady( f ) ) return GL_ALREADY_SIGNALED_;
	if ( !timeout ) return 0x911B;											// TIMEOUT_EXPIRED
	return CmdRoom( 1024 ) && SubmitAndWait() ? 0x911C : 0x911D;			// CONDITION_SATISFIED
}
void glGetSynciv( GLsync sync, GLenum pname, GLsizei, GLsizei *len, GLint *v )
{
	if ( len ) *len = 1;
	if ( v ) *v = pname == GL_SYNC_STATUS_ ? ( sync && FenceReady( (const Fence *)sync ) ? GL_SIGNALED_ : 0x9118 ) : 0;
}
void glDrawRangeElementsBaseVertex( GLenum mode, GLuint, GLuint, GLsizei count, GLenum type, const void *idx, GLint base )
{
	DrawCommon( mode, count, true, type, idx, base, 0 );
}

// ---- остальное из OpenGL ES 2 ----
void glDrawElements( GLenum mode, GLsizei count, GLenum type, const void *idx ) { DrawCommon( mode, count, true, type, idx, 0, 0 ); }
GLint glGetAttribLocation( GLuint prog, const GLchar *name )
{
	if ( !name || !s_programs.count( prog ) ) return -1;
	Program *p = s_programs[prog];
	Shader *vs = p->linked && s_shaders.count( p->vs ) ? s_shaders[p->vs] : NULL;
	if ( !vs ) return -1;
	for ( int k = 0; k < p->nAttribs; k++ )
		if ( vs->ins[k] == name ) return p->vsAttribLoc[k];
	return -1;
}
void glUniform2f( GLint loc, GLfloat x, GLfloat y ) { const GLfloat v[2] = { x, y }; UniformWrite( loc, v, 8, false, 0 ); }
void glUniform3f( GLint loc, GLfloat x, GLfloat y, GLfloat z ) { const GLfloat v[3] = { x, y, z }; UniformWrite( loc, v, 12, false, 0 ); }
void glUniform4f( GLint loc, GLfloat x, GLfloat y, GLfloat z, GLfloat w ) { const GLfloat v[4] = { x, y, z, w }; UniformWrite( loc, v, 16, false, 0 ); }
void glUniform2i( GLint loc, GLint x, GLint y ) { const GLint v[2] = { x, y }; UniformWrite( loc, v, 8, false, 0 ); }
void glUniform3i( GLint loc, GLint x, GLint y, GLint z ) { const GLint v[3] = { x, y, z }; UniformWrite( loc, v, 12, false, 0 ); }
void glUniform4i( GLint loc, GLint x, GLint y, GLint z, GLint w ) { const GLint v[4] = { x, y, z, w }; UniformWrite( loc, v, 16, false, 0 ); }
// элементы массива лежат в буфере констант с шагом 16 байт
static void UniformArray( GLint loc, GLsizei count, const void *v, int comps )
{
	if ( !v || loc < 0 ) return;
	for ( GLsizei i = 0; i < count; i++ )
		UniformWrite( loc + i, (const uint8_t *)v + (size_t)i * comps * 4, (size_t)comps * 4, false, 0 );
}
void glUniform1fv( GLint loc, GLsizei count, const GLfloat *v ) { UniformArray( loc, count, v, 1 ); }
void glUniform2fv( GLint loc, GLsizei count, const GLfloat *v ) { UniformArray( loc, count, v, 2 ); }
void glUniform3fv( GLint loc, GLsizei count, const GLfloat *v ) { UniformArray( loc, count, v, 3 ); }
void glUniform1iv( GLint loc, GLsizei count, const GLint *v )
{
	if ( !v || loc < 0 ) return;
	for ( GLsizei i = 0; i < count; i++ ) UniformWrite( loc + i, &v[i], 4, true, v[i] );
}
void glUniform2iv( GLint loc, GLsizei count, const GLint *v ) { UniformArray( loc, count, v, 2 ); }
void glUniform3iv( GLint loc, GLsizei count, const GLint *v ) { UniformArray( loc, count, v, 3 ); }
void glUniform4iv( GLint loc, GLsizei count, const GLint *v ) { UniformArray( loc, count, v, 4 ); }
// матрицы лежат столбцами по 16 байт (и mat2, и mat3)
void glUniformMatrix2fv( GLint loc, GLsizei count, GLboolean, const GLfloat *v )
{
	if ( !v || loc < 0 ) return;
	for ( GLsizei i = 0; i < count; i++ )
		for ( int c = 0; c < 2; c++ ) UniformWrite( loc + i * 2 + c, v + i * 4 + c * 2, 8, false, 0 );
}
void glUniformMatrix3fv( GLint loc, GLsizei count, GLboolean, const GLfloat *v )
{
	if ( !v || loc < 0 ) return;
	for ( GLsizei i = 0; i < count; i++ )
		for ( int c = 0; c < 3; c++ ) UniformWrite( loc + i * 3 + c, v + i * 9 + c * 3, 12, false, 0 );
}
void glUniformMatrix4fv( GLint loc, GLsizei count, GLboolean, const GLfloat *v )
{
	if ( v && count > 0 ) UniformWrite( loc, v, (size_t)count * 64, false, 0 );
}
void glTexParameterf( GLenum target, GLenum p, GLfloat v )
{
	Texture *t = BoundTex( target );
	if ( t && !SamplerSet( *t, p, v ) ) glTexParameteri( target, p, (GLint)v );
}
void glTexParameteriv( GLenum target, GLenum p, const GLint *v ) { if ( v ) glTexParameteri( target, p, v[0] ); }
void glCullFace( GLenum mode ) { s_cullFace = mode; }
void glBlendFuncSeparate( GLenum srcRgb, GLenum dstRgb, GLenum srcA, GLenum dstA )
{
	s_blendSrc = srcRgb; s_blendDst = dstRgb; s_blendSrcA = srcA; s_blendDstA = dstA;
}
void glBlendEquationSeparate( GLenum rgb, GLenum alpha ) { s_blendEq = rgb; s_blendEqA = alpha; }
void glRenderbufferStorage( GLenum target, GLenum ifmt, GLsizei w, GLsizei h ) { glRenderbufferStorageMultisample( target, 0, ifmt, w, h ); }
void glGenerateMipmap( GLenum target )
{
	Texture *t = BoundTex( target );
	if ( !t || !t->mem ) { GlError( GL_INVALID_OPERATION ); return; }
	if ( ( t->levels < 2 && !TexGrow( t ) ) || !t->cbFormat ) return;
	if ( t->kind == TEX_3D )
	{
		static int s_said;
		if ( s_said++ < 1 ) ps4glLog( "ps4gl: glGenerateMipmap of a 3D texture is not supported" );
		return;
	}
	t->usedFrame = s_frameNo;
	// видеокартой: каждый уровень — уменьшенный вдвое перенос предыдущего
	for ( int l = 1; l < t->levels; l++ )
	{
		for ( int z = 0; z < t->layers; z++ )
		{
			if ( !CmdRoom( 600 ) ) return;
			const Texture from = LevelView( t, l - 1, z ), to = LevelView( t, l, z );
			Target g;
			g.color = to.mem; g.pitch = to.pitch; g.w = to.w; g.h = to.h; g.rows = to.rows;
			g.cbFormat = to.cbFormat; g.cbNumber = to.cbNumber; g.swap = to.bgra ? 1 : 0;
			BlitTexture( &from, g, 0, 0, from.w, from.h, 0, 0, to.w, to.h, GL_LINEAR );
		}
		t->filled |= 1u << l;
	}
	memset( s_ctxValid, 0, sizeof( s_ctxValid ) );
}
void glLineWidth( GLfloat ) {}
void glHint( GLenum, GLenum ) {}
void glSampleCoverage( GLfloat, GLboolean ) {}
void glReleaseShaderCompiler( void ) {}
void glValidateProgram( GLuint ) {}
// Готовых двоичных программ драйвер не отдаёт: GL_NUM_PROGRAM_BINARY_FORMATS равно 0.
void glGetProgramBinary( GLuint, GLsizei, GLsizei *len, GLenum *, void * ) { if ( len ) *len = 0; GlError( GL_INVALID_OPERATION ); }
void glProgramBinary( GLuint, GLenum, const void *, GLsizei ) { GlError( GL_INVALID_ENUM ); }
void glProgramParameteri( GLuint, GLenum, GLint ) {}
void *glMapBufferOES( GLenum target, GLenum )
{
	Buffer *b = BufferTargetOk( target ) ? FindBuffer( s_boundBuffer[BufferSlot( target )] ) : NULL;
	if ( !b ) { GlError( GL_INVALID_OPERATION ); return NULL; }
	return glMapBufferRange( target, 0, (GLsizeiptr)b->size, 2 );
}
void glPushGroupMarkerEXT( GLsizei, const GLchar * ) {}
void glPopGroupMarkerEXT( void ) {}
void glObjectLabelKHR( GLenum, GLuint, GLsizei, const GLchar * ) {}

}	// extern "C"

// Таблица имя -> функция для ps4glGetProcAddress
struct GlEntry { const char *name; void *fn; };
static const GlEntry s_glTable[] =
{
#define PS4GL_FN( name ) { #name, (void *)&name },
#include "gen/ps4gl_functions.inc"
#undef PS4GL_FN
	{ NULL, NULL }
};

// RoStation: поверхность вне экрана. Удалять их пока некому: Android-программы делают одну.
void *ps4glCreateOffscreen( int w, int h )
{
	Texture *t = new Texture();
	if ( TexAlloc( t, w, h ) ) return t;
	delete t;
	return NULL;
}
int ps4glDrawTo( void *offscreen )
{
	s_fbChanged = true;
	s_pbuffer = (Texture *)offscreen;
	if ( !s_pbuffer ) return 1;
	TexChooseFormat( &s_pbufferDepth, 0x88F0, 0x84F9, 0x84FA );
	return TexAlloc( &s_pbufferDepth, s_pbuffer->w, s_pbuffer->h ) ? 1 : 0;
}

void *ps4glGetProcAddress( const char *name )
{
	for ( const GlEntry *e = s_glTable; e->name; e++ )
		if ( !strcmp( e->name, name ) )
			return e->fn;
	// имена расширений: glXxxEXT, glXxxOES, glXxxKHR — те же функции
	const size_t n = strlen( name );
	if ( n > 5 && ( !strcmp( name + n - 3, "EXT" ) || !strcmp( name + n - 3, "OES" ) || !strcmp( name + n - 3, "KHR" ) ) )
		return ps4glGetProcAddress( std::string( name, n - 3 ).c_str() );
	return NULL;
}

// RoStation: последний точно показанный кадр, уменьшенный вчетверо (480x270), RGB снизу вверх, как в BMP
void ps4glGrab( uint8_t *bgr )
{
	const uint32_t *fb = s_fb[( s_fbIdx + 1 ) % 3];
	std::vector<uint32_t> row( SCREEN_W );
	for ( int y = 0; y < SCREEN_H / 2; y++ )
	{
		memcpy( row.data(), fb + (size_t)( SCREEN_H - 1 - y * 2 ) * SCREEN_W, (size_t)SCREEN_W * 4 );
		for ( int x = 0; x < SCREEN_W / 2; x++, bgr += 3 ) memcpy( bgr, &row[x * 2], 3 );
	}
}
// RoStation: проверка в эмуляторе — всё, кроме самой отправки видеокарте.
void ps4glWithoutGpu( void ) { s_noGpu = true; }
// Состояние нового контекста EGL. Объекты остаются: номера у программ не пересекаются.
void ps4glResetState( void )
{
	glBindVertexArray( 0 );
	for ( Attrib &a : s_attr ) a = Attrib();
	memset( s_boundBuffer, 0, sizeof( s_boundBuffer ) );
	memset( s_bound, 0, sizeof( s_bound ) );
	memset( s_uniformBuffers, 0, sizeof( s_uniformBuffers ) );
	memset( s_boundSampler, 0, sizeof( s_boundSampler ) );
	memset( s_enabled, 0, sizeof( s_enabled ) );
	s_enabled[CapSlot( GL_DITHER )] = GL_TRUE;
	s_activeUnit = 0; s_curProgram = 0; s_drawFbo = s_readFbo = 0; s_boundRb = 0; s_glError = 0;
	s_blendSrc = s_blendSrcA = GL_ONE; s_blendDst = s_blendDstA = GL_ZERO; s_blendEq = s_blendEqA = 0x8006;
	s_cullFace = GL_BACK; s_frontFace = GL_CCW; s_depthFunc = GL_LESS; s_depthMask = GL_TRUE;
	s_polyFactor = s_polyUnits = 0; s_depthNear = 0; s_depthFar = s_clearDepth = 1; s_clearStencil = 0;
	s_st[0] = s_st[1] = StencilFace();
	for ( int i = 0; i < 4; i++ ) { s_colorMask[i] = 1; s_clearColor[i] = s_blendColor[i] = 0; }
	const GLint whole[4] = { 0, 0, SCREEN_W, SCREEN_H };
	memcpy( s_viewport, whole, sizeof( whole ) ); memcpy( s_scissor, whole, sizeof( whole ) );
	s_unpackAlign = s_packAlign = 4; s_unpackRow = s_unpackImage = s_skipPixels = s_skipRows = s_skipImages = 0;
	s_fbChanged = true;
}
