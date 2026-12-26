// Upstream's `PlaybackStream` over Windows' `waveOut`, which every Windows has
// and which converts to whatever the sound device runs at. FMOD's Java
// `AudioDevice` path and WebRTC's `AudioTrack` in `audio_classes.cpp` play
// through it. The buffers are the caller's own: each is handed back through the
// drain callback once it has been heard.
#include <windows.h>
#include <mmsystem.h>

#include <cstdint>
#include <cstdio>
#include <cwchar>
#include <deque>
#include <memory>
#include <mutex>
#include <thread>
#include <vector>

#include "pipewire_backend.h"

namespace cordial::audio {

namespace {

struct Block {
    WAVEHDR header{};
    void* context = nullptr;
    std::vector<char> quieter;
};

/** The settings' volume, 0 to 100 percent. */
int chosen_volume() {
    wchar_t raw[16] = {};
    const DWORD n = GetEnvironmentVariableW(L"TONIC_VOLUME", raw, 16);
    if (n == 0 || n >= 16) return 100;
    const int percent = static_cast<int>(wcstol(raw, nullptr, 10));
    return percent < 0 ? 0 : percent > 100 ? 100 : percent;
}

/** The device the player named in the settings, or Windows's own choice. */
UINT chosen_device() {
    wchar_t wanted[MAXPNAMELEN] = {};
    wchar_t raw[256] = {};
    const DWORD n = GetEnvironmentVariableW(L"CORDIAL_WIN_AUDIO_DEVICE", raw, 256);
    if (n == 0 || n >= 256) return WAVE_MAPPER;
    lstrcpynW(wanted, raw, MAXPNAMELEN);
    for (UINT device = 0; device < waveOutGetNumDevs(); ++device) {
        WAVEOUTCAPSW caps = {};
        if (waveOutGetDevCapsW(device, &caps, sizeof(caps)) == MMSYSERR_NOERROR &&
            lstrcmpW(caps.szPname, wanted) == 0) {
            return device;
        }
    }
    return WAVE_MAPPER;
}

}  // namespace

struct PlaybackStream::Impl {
    std::mutex lock;
    HWAVEOUT out = nullptr;
    HANDLE finished = nullptr;
    std::thread worker;
    bool stopping = false;
    bool active = false;
    uint32_t max_pending = 2;
    uint32_t enqueued = 0;
    int volume = 100;
    uint32_t bits = 16;
    std::deque<std::unique_ptr<Block>> pending;
    DrainCallback drain = nullptr;
    void* drain_user = nullptr;

    // Buffers finish in the order they were given.
    void run() {
        for (;;) {
            WaitForSingleObject(finished, 100);
            std::vector<void*> done;
            DrainCallback callback;
            void* user;
            {
                std::lock_guard<std::mutex> guard(lock);
                if (stopping) return;
                while (!pending.empty() && (pending.front()->header.dwFlags & WHDR_DONE)) {
                    waveOutUnprepareHeader(out, &pending.front()->header, sizeof(WAVEHDR));
                    done.push_back(pending.front()->context);
                    pending.pop_front();
                }
                callback = drain;
                user = drain_user;
            }
            // Outside the lock: the callback takes the caller's, which the
            // caller holds while it enqueues.
            if (callback) {
                for (void* context : done) callback(context, user);
            }
        }
    }

    // With the lock held. Nothing is reported drained.
    void drop() {
        if (!out) return;
        waveOutReset(out);
        for (auto& block : pending) waveOutUnprepareHeader(out, &block->header, sizeof(WAVEHDR));
        pending.clear();
        // A reset also ends a pause.
        if (!active) waveOutPause(out);
    }
};

PlaybackStream::PlaybackStream() : impl_(new Impl) {}

PlaybackStream::~PlaybackStream() {
    close();
    delete impl_;
}

bool PlaybackStream::open(uint32_t rate_hz, uint32_t channels, uint32_t bits_per_sample,
                          uint32_t container_bits, bool big_endian, uint32_t max_pending_buffers,
                          const std::string&) {
    close();
    if (big_endian || rate_hz == 0 || channels == 0 || channels > 2 || bits_per_sample != container_bits ||
        (bits_per_sample != 8 && bits_per_sample != 16)) {
        std::fprintf(stderr, "sound: unsupported format, %u Hz, %u channels, %u bits\n", rate_hz, channels,
                     bits_per_sample);
        return false;
    }
    WAVEFORMATEX format{};
    format.wFormatTag = WAVE_FORMAT_PCM;
    format.nChannels = static_cast<WORD>(channels);
    format.nSamplesPerSec = rate_hz;
    format.wBitsPerSample = static_cast<WORD>(bits_per_sample);
    format.nBlockAlign = static_cast<WORD>(channels * bits_per_sample / 8);
    format.nAvgBytesPerSec = rate_hz * format.nBlockAlign;

    std::lock_guard<std::mutex> guard(impl_->lock);
    impl_->finished = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (!impl_->finished) return false;
    const MMRESULT result = waveOutOpen(&impl_->out, chosen_device(), &format,
                                        reinterpret_cast<DWORD_PTR>(impl_->finished), 0, CALLBACK_EVENT);
    if (result != MMSYSERR_NOERROR) {
        std::fprintf(stderr, "sound: Windows would not open the sound device (error %u)\n", result);
        CloseHandle(impl_->finished);
        impl_->finished = nullptr;
        impl_->out = nullptr;
        return false;
    }
    std::fprintf(stderr, "sound: playing at %u Hz, %u channels\n", rate_hz, channels);
    impl_->max_pending = max_pending_buffers > 0 ? max_pending_buffers : 2;
    impl_->volume = chosen_volume();
    impl_->bits = bits_per_sample;
    impl_->enqueued = 0;
    impl_->stopping = false;
    impl_->active = false;
    waveOutPause(impl_->out);
    impl_->worker = std::thread([this] { impl_->run(); });
    return true;
}

void PlaybackStream::close() {
    {
        std::lock_guard<std::mutex> guard(impl_->lock);
        if (!impl_->out) return;
        impl_->stopping = true;
        SetEvent(impl_->finished);
    }
    if (impl_->worker.joinable()) impl_->worker.join();
    std::lock_guard<std::mutex> guard(impl_->lock);
    impl_->drop();
    waveOutClose(impl_->out);
    CloseHandle(impl_->finished);
    impl_->out = nullptr;
    impl_->finished = nullptr;
}

bool PlaybackStream::enqueue(const void* data, uint32_t size, void* buffer_context) {
    std::lock_guard<std::mutex> guard(impl_->lock);
    if (!impl_->out || impl_->pending.size() >= impl_->max_pending) return false;
    auto block = std::make_unique<Block>();
    block->context = buffer_context;
    block->header.lpData = static_cast<LPSTR>(const_cast<void*>(data));
    block->header.dwBufferLength = size;
    // A copy is scaled, since the caller's samples are not ours to change.
    if (impl_->volume < 100) {
        const char* from = static_cast<const char*>(data);
        block->quieter.assign(from, from + size);
        if (impl_->bits == 16) {
            auto* samples = reinterpret_cast<int16_t*>(block->quieter.data());
            for (uint32_t i = 0; i < size / 2; ++i) {
                samples[i] = static_cast<int16_t>(samples[i] * impl_->volume / 100);
            }
        } else {
            auto* samples = reinterpret_cast<uint8_t*>(block->quieter.data());
            for (uint32_t i = 0; i < size; ++i) {
                samples[i] = static_cast<uint8_t>((samples[i] - 128) * impl_->volume / 100 + 128);
            }
        }
        block->header.lpData = block->quieter.data();
    }
    if (waveOutPrepareHeader(impl_->out, &block->header, sizeof(WAVEHDR)) != MMSYSERR_NOERROR) return false;
    if (waveOutWrite(impl_->out, &block->header, sizeof(WAVEHDR)) != MMSYSERR_NOERROR) {
        waveOutUnprepareHeader(impl_->out, &block->header, sizeof(WAVEHDR));
        return false;
    }
    impl_->pending.push_back(std::move(block));
    ++impl_->enqueued;
    return true;
}

void PlaybackStream::clear() {
    std::lock_guard<std::mutex> guard(impl_->lock);
    impl_->drop();
    impl_->enqueued = 0;
}

void PlaybackStream::set_drain_callback(DrainCallback cb, void* user) {
    std::lock_guard<std::mutex> guard(impl_->lock);
    impl_->drain = cb;
    impl_->drain_user = user;
}

void PlaybackStream::set_active(bool active) {
    std::lock_guard<std::mutex> guard(impl_->lock);
    impl_->active = active;
    if (!impl_->out) return;
    if (active) {
        waveOutRestart(impl_->out);
    } else {
        waveOutPause(impl_->out);
    }
}

// `waveOut`'s volume is the whole program's, so per-stream volume is left to
// the engine's own mixer.
void PlaybackStream::set_volume_linear(float) {}

void PlaybackStream::set_mute(bool) {}

PlaybackStream::QueueState PlaybackStream::state() const {
    std::lock_guard<std::mutex> guard(impl_->lock);
    return {static_cast<uint32_t>(impl_->pending.size()), impl_->enqueued};
}

}  // namespace cordial::audio
