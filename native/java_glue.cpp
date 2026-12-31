// What the Java layer (third_party/android_java) needs from its host, for the PS4.
#include <cstdlib>
#include <cstring>
#include <map>
#include <mutex>
#include <string>
#include "cordial_log.h"
#include "pipewire_backend.h"

extern "C" int rs_android_log(int prio, const char* tag, const char* text);

extern "C" {
bool cordial_log_enabled(int level, const char*) { return level <= CORDIAL_LOG_DEBUG; }
void cordial_log(int level, const char* target, const char* text) {
    static const int prio[] = {6, 6, 5, 4, 3, 2};
    rs_android_log(prio[level < 0 || level > 5 ? 0 : level], target, text);
}
// The list of what the client asked for and nobody has written: each once.
void cordial_unimplemented_record(unsigned, const char* detail) {
    static std::mutex m;
    static std::map<std::string, bool> seen;
    std::lock_guard<std::mutex> l(m);
    if (detail && seen.emplace(detail, true).second) rs_android_log(5, "java-missing", detail);
}

// android LocalStorage. Kept in memory only: nothing about an account is written to the disk yet.
static std::mutex g_store_lock;
static std::map<std::pair<long long, std::string>, std::string> g_store;
int cordial_local_storage_get(long long user, const char* key, char* out, size_t cap, int* found, size_t* len) {
    if (!key || !out || !found || !len) return -1;
    std::lock_guard<std::mutex> l(g_store_lock);
    auto i = g_store.find({user, key});
    *found = 0; *len = 0;
    if (i == g_store.end()) return 0;
    *len = i->second.size();
    if (i->second.size() + 1 > cap) return 0;
    memcpy(out, i->second.c_str(), i->second.size() + 1);
    *found = 1;
    return 0;
}
int cordial_local_storage_set(long long user, const char* key, const char* value, size_t len) {
    if (!key || !value) return -1;
    std::lock_guard<std::mutex> l(g_store_lock);
    g_store[{user, key}] = std::string(value, len);
    return 0;
}
int cordial_local_storage_delete(long long user, const char* key) {
    if (!key) return -1;
    std::lock_guard<std::mutex> l(g_store_lock);
    g_store.erase({user, key});
    return 0;
}
int cordial_local_storage_delete_user(long long user) {
    std::lock_guard<std::mutex> l(g_store_lock);
    for (auto i = g_store.begin(); i != g_store.end();) i = i->first.first == user ? g_store.erase(i) : std::next(i);
    return 0;
}
int cordial_audio_backend_is_aaudio(void) { return 0; }

void rs_java_environment(const char* files, const char* version) {
    setenv("CORDIAL_FILES_DIR", files, 1);
    if (version && *version) setenv("CORDIAL_ENGINE_VERSION", version, 1);
}
// Whether an exception thrown in this program can be caught in it: the Java layer relies on that.
int rs_exceptions_work(void) {
    try { throw std::string("test"); } catch (const std::string& s) { return s == "test"; }
}
}

// No sound yet: every stream says that it could not be opened.
namespace cordial::audio {
struct PlaybackStream::Impl {};
struct CaptureStream::Impl {};
PlaybackStream::PlaybackStream() : impl_(nullptr) {}
PlaybackStream::~PlaybackStream() = default;
bool PlaybackStream::open(uint32_t, uint32_t, uint32_t, uint32_t, bool, uint32_t, const std::string&) { return false; }
void PlaybackStream::close() {}
bool PlaybackStream::enqueue(const void*, uint32_t, void*) { return false; }
void PlaybackStream::clear() {}
void PlaybackStream::set_drain_callback(DrainCallback, void*) {}
void PlaybackStream::set_active(bool) {}
void PlaybackStream::set_volume_linear(float) {}
CaptureStream::CaptureStream() : impl_(nullptr) {}
CaptureStream::~CaptureStream() = default;
bool CaptureStream::open(uint32_t, uint32_t, const std::string&) { return false; }
void CaptureStream::close() {}
bool CaptureStream::is_open() const { return false; }
uint32_t CaptureStream::read(void*, uint32_t) { return 0; }
std::vector<DeviceInfo> enumerate_devices() { return {}; }
std::string resolve_input_target(const std::string&) { return {}; }
std::string configured_input_device() { return {}; }
std::string configured_output_device() { return {}; }
uint32_t active_capture_streams() { return 0; }
bool host_backend_available() { return false; }
}
