// Test-only Windows Media Format SDK bridge. Never linked into Bear Player.
// Run through windows_wma.py in a Visual Studio Developer Command Prompt.
#define NOMINMAX
#include <windows.h>
#include <mmreg.h>
#include <wmsdk.h>
#include <nserror.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <fstream>
#include <vector>

using Microsoft::WRL::ComPtr;
static void check(HRESULT status, const char* step) {
    if (FAILED(status)) {
        std::fprintf(stderr, "%s failed (0x%08lX)\n", step,
            static_cast<unsigned long>(status));
        throw status;
    }
}
#define CHECK(expr) check((expr), #expr)

static WAVEFORMATEX wave(IWMMediaProps* props, DWORD* mask = nullptr) {
    DWORD size = 0;
    CHECK(props->GetMediaType(nullptr, &size));
    if (size < sizeof(WM_MEDIA_TYPE)) throw E_INVALIDARG;
    std::vector<BYTE> data(size);
    auto type = reinterpret_cast<WM_MEDIA_TYPE*>(data.data());
    CHECK(props->GetMediaType(type, &size));
    if (type->formattype != WMFORMAT_WaveFormatEx ||
        !type->pbFormat || type->cbFormat < sizeof(WAVEFORMATEX))
            throw E_INVALIDARG;
    auto fmt = *reinterpret_cast<WAVEFORMATEX*>(type->pbFormat);
    if (fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE
        && type->cbFormat >= sizeof(WAVEFORMATEXTENSIBLE)) {
        auto ext = reinterpret_cast<WAVEFORMATEXTENSIBLE*>(type->pbFormat);
        fmt.wFormatTag = static_cast<WORD>(ext->SubFormat.Data1);
        if (mask) *mask = ext->dwChannelMask;
    }
    return fmt;
}

static bool pcm(IWMMediaProps* props, DWORD rate, WORD channels) {
    DWORD mask = 0;
    auto fmt = wave(props, &mask);
    // The portable comparator expects FL, FR, FC, LFE, then paired
    // back or side speakers. Reject wide-front and other arrangements.
    if (channels == 6 && mask != 0x3f && mask != 0x60f) return false;
    if (channels == 8 && mask != 0x63f) return false;
    return fmt.wFormatTag == WAVE_FORMAT_PCM && fmt.wBitsPerSample == 16 &&
        fmt.nSamplesPerSec == rate && fmt.nChannels == channels &&
        fmt.nBlockAlign == 2 * channels;
}

static void select_input(IWMWriter* writer, DWORD rate, WORD channels) {
    DWORD count = 0;
    CHECK(writer->GetInputFormatCount(0, &count));
    bool found = false;
    for (DWORD i = 0; i < count; ++i) {
        ComPtr<IWMInputMediaProps> input;
        CHECK(writer->GetInputFormat(0, i, &input));
        if (!pcm(input.Get(), rate, channels)) continue;
        CHECK(writer->SetInputProps(0, input.Get()));
        found = true;
        break;
    }
    if (!found) throw E_NOINTERFACE;
}

static void write_samples(IWMWriter* writer, DWORD rate, WORD channels) {
    std::ifstream source("source.s16", std::ios::binary);
    if (!source) throw E_FAIL;
    CHECK(writer->SetOutputFilename(L"sample.wma"));
    CHECK(writer->BeginWriting());
    QWORD frames = 0;
    // Six channels require 12-byte alignment even on non-final writes.
    const DWORD capacity = 4096 - 4096 % (channels * 2);
    for (;;) {
        ComPtr<INSSBuffer> sample;
        CHECK(writer->AllocateSample(capacity, &sample));
        BYTE* data = nullptr;
        CHECK(sample->GetBuffer(&data));
        source.read(reinterpret_cast<char*>(data), capacity);
        auto bytes = static_cast<DWORD>(source.gcount());
        if (source.bad() || bytes % (channels * 2)) throw E_FAIL;
        if (!bytes) break;
        CHECK(sample->SetLength(bytes));
        CHECK(writer->WriteSample(0, frames * 10000000ULL / rate,
            0, sample.Get()));
        frames += bytes / (channels * 2);
    }
    CHECK(writer->EndWriting());
    if (!frames) throw E_FAIL;
}

static void encode(IWMProfileManager* manager, IWMStreamConfig* config,
    DWORD rate, WORD channels) {
    ComPtr<IWMProfile> profile;
    CHECK(manager->CreateEmptyProfile(WMT_VER_9_0, &profile));
    CHECK(config->SetStreamNumber(1));
    WCHAR name[] = L"Audio";
    CHECK(config->SetStreamName(name));
    CHECK(config->SetConnectionName(name));
    CHECK(profile->AddStream(config));
    ComPtr<IWMWriter> writer;
    CHECK(WMCreateWriter(nullptr, &writer));
    CHECK(writer->SetProfile(profile.Get()));
    select_input(writer.Get(), rate, channels);
    write_samples(writer.Get(), rate, channels);
}

static void discrete_output(IWMSyncReader* reader, DWORD rate, WORD channels) {
    BOOL discrete = TRUE;
    DWORD speakers = 0; // DSSPEAKER_DIRECTOUT
    CHECK(reader->SetOutputSetting(0, g_wszEnableDiscreteOutput,
        WMT_TYPE_BOOL,
        reinterpret_cast<BYTE*>(&discrete), sizeof(discrete)));
    CHECK(reader->SetOutputSetting(0, g_wszSpeakerConfig, WMT_TYPE_DWORD,
        reinterpret_cast<BYTE*>(&speakers), sizeof(speakers)));
    DWORD count = 0;
    CHECK(reader->GetOutputFormatCount(0, &count));
    bool found = false;
    for (DWORD i = 0; i < count; ++i) {
        ComPtr<IWMOutputMediaProps> format;
        CHECK(reader->GetOutputFormat(0, i, &format));
        if (!pcm(format.Get(), rate, channels)) continue;
        CHECK(reader->SetOutputProps(0, format.Get()));
        found = true;
        break;
    }
    if (!found) throw E_NOINTERFACE;
}

static void reference(DWORD rate, WORD channels) {
    ComPtr<IWMSyncReader> reader;
    CHECK(WMCreateSyncReader(nullptr, 0, &reader));
    CHECK(reader->Open(L"sample.wma"));
    if (channels > 2) discrete_output(reader.Get(), rate, channels);
    ComPtr<IWMOutputMediaProps> props;
    CHECK(reader->GetOutputProps(0, &props));
    if (!pcm(props.Get(), rate, channels)) throw E_NOINTERFACE;
    std::ofstream out("reference.s16", std::ios::binary);
    for (;;) {
        ComPtr<INSSBuffer> sample;
        QWORD time = 0, duration = 0;
        DWORD flags = 0, output = 0;
        WORD stream = 0;
        HRESULT hr = reader->GetNextSample(1, &sample, &time,
            &duration, &flags, &output, &stream);
        if (hr == NS_E_NO_MORE_SAMPLES) break;
        CHECK(hr);
        BYTE* data = nullptr;
        DWORD bytes = 0;
        CHECK(sample->GetBufferAndLength(&data, &bytes));
        out.write(reinterpret_cast<const char*>(data), bytes);
        if (!out) throw E_FAIL;
    }
    CHECK(reader->Close());
    out.close();
    if (!out) throw E_FAIL;
}

// The Format SDK stream property is a UTF-16 class name, unlike the
// integer mode used by the Media Foundation encoder.
static void voice_class(IWMStreamConfig* config, const char* mode) {
    std::wstring value;
    if (!std::strcmp(mode, "music")) value = g_wszMusicClassMode;
    else if (!std::strcmp(mode, "speech")) value = g_wszSpeechClassMode;
    else if (!std::strcmp(mode, "mixed")) value = g_wszMixedClassMode;
    else throw E_INVALIDARG;
    ComPtr<IWMPropertyVault> vault;
    CHECK(config->QueryInterface(IID_PPV_ARGS(&vault)));
    DWORD bytes = static_cast<DWORD>((value.size() + 1) * sizeof(WCHAR));
    CHECK(vault->SetProperty(g_wszMusicSpeechClassMode, WMT_TYPE_STRING,
        reinterpret_cast<BYTE*>(value.data()), bytes));
    WCHAR stored[64] = {};
    DWORD size = sizeof(stored);
    WMT_ATTR_DATATYPE type;
    CHECK(vault->GetPropertyByName(g_wszMusicSpeechClassMode, &type,
        reinterpret_cast<BYTE*>(stored), &size));
    if (type != WMT_TYPE_STRING || size != bytes ||
        std::memcmp(value.c_str(), stored, bytes))
        throw E_FAIL;
    std::printf("requested WMA Voice class %s\n", mode);
}

struct Request {
    int tag;
    DWORD rate;
    WORD channels;
    bool vbr;
    DWORD index;
    bool list;
    const char* mode;

    bool accepts(const WAVEFORMATEX& fmt) {
        if (fmt.wFormatTag != tag || fmt.nSamplesPerSec != rate ||
            fmt.nChannels != channels) return false;
        if (list || !index) return true;
        --index;
        return false;
    }
};

static bool enable_vbr(IWMCodecInfo3* codecs, DWORD i) {
    BOOL on = TRUE;
    DWORD passes = 1;
    if (FAILED(codecs->SetCodecEnumerationSetting(
        WMMEDIATYPE_Audio, i, g_wszVBREnabled, WMT_TYPE_BOOL,
        reinterpret_cast<BYTE*>(&on), sizeof(on)))) return false;
    return SUCCEEDED(codecs->SetCodecEnumerationSetting(
        WMMEDIATYPE_Audio, i, g_wszNumPasses, WMT_TYPE_DWORD,
        reinterpret_cast<BYTE*>(&passes), sizeof(passes)));
}

static bool try_codec(IWMProfileManager* manager, IWMCodecInfo3* codecs,
    DWORD i, Request& request) {
    DWORD formats = 0;
    if (FAILED(codecs->GetCodecFormatCount(
        WMMEDIATYPE_Audio, i, &formats))) return false;
    for (DWORD j = 0; j < formats; ++j) {
        ComPtr<IWMStreamConfig> config;
        if (FAILED(codecs->GetCodecFormat(
            WMMEDIATYPE_Audio, i, j, &config))) continue;
        ComPtr<IWMMediaProps> props;
        CHECK(config.As(&props));
        auto fmt = wave(props.Get());
        if (!request.accepts(fmt)) continue;
        std::printf("codec %lu format %lu tag %04x rate %lu "
                    "channels %u bytes/sec %lu\n",
            i, j, static_cast<unsigned>(request.tag), request.rate,
            static_cast<unsigned>(request.channels), fmt.nAvgBytesPerSec);
        if (request.list) continue;
        std::fflush(stdout);
        if (request.mode) voice_class(config.Get(), request.mode);
        encode(manager, config.Get(), request.rate, request.channels);
        reference(request.rate, request.channels);
        return true;
    }
    return false;
}

static int generate(Request request) {
    if (!request.channels || request.channels > 8 ||
        (request.mode && request.tag != 10)) throw E_INVALIDARG;
    ComPtr<IWMProfileManager> manager;
    CHECK(WMCreateProfileManager(&manager));
    ComPtr<IWMCodecInfo3> codecs;
    CHECK(manager.As(&codecs));
    DWORD count = 0;
    CHECK(codecs->GetCodecInfoCount(WMMEDIATYPE_Audio, &count));
    for (DWORD i = 0; i < count; ++i) {
        if (request.vbr && !enable_vbr(codecs.Get(), i)) continue;
        if (try_codec(manager.Get(), codecs.Get(), i, request)) return 0;
    }
    if (request.list) return 0;
    std::fprintf(stderr, "No matching installed codec format\n");
    return 2;
}

int main(int argc, char** argv) {
    const bool capture = argc == 4 && !std::strcmp(argv[1], "--reference");
    if ((!capture && argc != 6 && argc != 7) ||
        FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 1;
    int status = 1;
    try {
        if (capture) {
            // Decode the supplied signal directly.
            reference(std::atoi(argv[2]),
                static_cast<WORD>(std::atoi(argv[3])));
            status = 0;
        } else {
            Request request = {
                std::atoi(argv[1]),
                static_cast<DWORD>(std::atoi(argv[2])),
                static_cast<WORD>(std::atoi(argv[3])),
                std::atoi(argv[4]) != 0,
                static_cast<DWORD>(std::atoi(argv[5])),
                !std::strcmp(argv[5], "list"),
                argc == 7 ? argv[6] : nullptr
            };
            status = generate(request);
        }
    } catch (HRESULT hr) {
        std::fprintf(stderr, "Windows Media fixture failed (0x%08lX)\n",
                     static_cast<unsigned long>(hr));
    }
    CoUninitialize();
    return status;
}
