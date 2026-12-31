// What the Java layer (third_party/android_java) needs from its host, for the PS4.
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstring>
#include <deque>
#include <thread>
#include <vector>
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

extern "C" int rs_audio_open(uint32_t rate, uint32_t channels);
extern "C" int rs_audio_output(int port, const void* data);
extern "C" void rs_audio_close(int port);

// Playback through the system's sound port (crates/app/src/audio.rs); no microphone.
namespace cordial::audio {
struct PlaybackStream::Impl {
    static constexpr uint32_t kFrames = 512;
    struct Buffer { const uint8_t* data; uint32_t bytes, at; void* context; };
    std::mutex lock;
    std::deque<Buffer> queue;
    uint32_t channels = 2, depth = 4;
    DrainCallback drained = nullptr;
    void* user = nullptr;
    std::atomic<bool> active{false}, stop{false};
    std::atomic<float> volume{1.0f};
    int port = -1;
    std::thread thread;

    // The port waits for its hardware, so this loop needs no clock. Silence when nothing is queued.
    void run() {
        std::vector<int16_t> block(kFrames * channels);
        std::vector<void*> done;
        while (!stop.load()) {
            uint8_t* out = reinterpret_cast<uint8_t*>(block.data());
            const size_t want = block.size() * 2;
            size_t have = 0;
            DrainCallback cb;
            void* who;
            {
                std::lock_guard<std::mutex> l(lock);
                while (active.load() && have < want && !queue.empty()) {
                    Buffer& b = queue.front();
                    const size_t n = std::min<size_t>(want - have, b.bytes - b.at);
                    std::memcpy(out + have, b.data + b.at, n);
                    have += n; b.at += static_cast<uint32_t>(n);
                    if (b.at == b.bytes) { done.push_back(b.context); queue.pop_front(); }
                }
                cb = drained; who = user;
            }
            std::memset(out + have, 0, want - have);
            const float v = volume.load();
            if (v < 0.999f) for (int16_t& x : block) x = static_cast<int16_t>(x * v);
            // Outside the lock: the callback may enqueue again.
            for (void* c : done) if (cb) cb(c, who);
            done.clear();
            if (rs_audio_output(port, block.data()) < 0) std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
    }
};
struct CaptureStream::Impl {};
PlaybackStream::PlaybackStream() : impl_(new Impl) {}
PlaybackStream::~PlaybackStream() { close(); delete impl_; }
bool PlaybackStream::open(uint32_t rate, uint32_t channels, uint32_t bits, uint32_t container, bool big_endian, uint32_t depth, const std::string&) {
    close();
    if (bits != 16 || container != 16 || big_endian) return false;
    impl_->port = rs_audio_open(rate, channels);
    if (impl_->port < 0) return false;
    impl_->channels = channels;
    impl_->depth = depth ? depth : 4;
    impl_->stop = false;
    impl_->thread = std::thread([i = impl_] { i->run(); });
    return true;
}
void PlaybackStream::close() {
    if (impl_->port < 0) return;
    impl_->stop = true;
    if (impl_->thread.joinable()) impl_->thread.join();
    rs_audio_close(impl_->port);
    impl_->port = -1;
    impl_->active = false;
    clear();
}
bool PlaybackStream::enqueue(const void* data, uint32_t bytes, void* context) {
    std::lock_guard<std::mutex> l(impl_->lock);
    if (impl_->port < 0 || !data || !bytes || impl_->queue.size() >= impl_->depth) return false;
    impl_->queue.push_back({static_cast<const uint8_t*>(data), bytes, 0, context});
    return true;
}
void PlaybackStream::clear() { std::lock_guard<std::mutex> l(impl_->lock); impl_->queue.clear(); }
void PlaybackStream::set_drain_callback(DrainCallback cb, void* user) { std::lock_guard<std::mutex> l(impl_->lock); impl_->drained = cb; impl_->user = user; }
void PlaybackStream::set_active(bool on) { impl_->active = on; }
void PlaybackStream::set_volume_linear(float v) { impl_->volume = v < 0 ? 0 : v > 1 ? 1 : v; }
extern "C" int rs_audio_check(void) {
    static const int16_t quiet[1024] = {};
    std::atomic<int> back{0};
    PlaybackStream s;
    if (!s.open(48000, 2, 16, 16, false, 4, {})) return -1;
    s.set_drain_callback([](void*, void* n) { ++*static_cast<std::atomic<int>*>(n); }, &back);
    s.set_active(true);
    for (int i = 0, tries = 0; i < 20 && tries < 500;) {
        if (s.enqueue(quiet, sizeof(quiet), nullptr)) i++;
        else { tries++; std::this_thread::sleep_for(std::chrono::milliseconds(2)); }
    }
    for (int k = 0; k < 100 && back < 20; k++) std::this_thread::sleep_for(std::chrono::milliseconds(2));
    s.close();
    return back;
}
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
