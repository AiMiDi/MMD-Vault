#include "mmd_bridge.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <limits>
#include <memory>
#include <mutex>
#include <new>
#include <string>
#include <unordered_map>
#include <vector>

#include <libMMD/Base/Log.h>
#include <libMMD/Model/MMD/PMDFile.h>
#include <libMMD/Model/MMD/PMXFile.h>
#include <libMMD/Model/MMD/VMDFile.h>
#include <libMMD/Model/MMD/VPDFile.h>

namespace {

struct CapturedLog {
    int level;
    std::string message;
};

thread_local std::vector<CapturedLog>* g_tls_logs = nullptr;

class CaptureSink final : public spdlog::sinks::sink {
public:
    void log(const spdlog::details::log_msg& msg) override {
        if (g_tls_logs != nullptr && g_tls_logs->size() < 64) {
            g_tls_logs->push_back(CapturedLog{
                static_cast<int>(msg.level),
                std::string(msg.payload.data(), msg.payload.size()),
            });
        }
    }
    void flush() override {}
    void set_pattern(const std::string&) override {}
    void set_formatter(std::unique_ptr<spdlog::formatter>) override {}
};

void ensure_silent_libmmd_logger() {
    static std::once_flag once;
    std::call_once(once, []() {
        auto logger = libmmd::Singleton<libmmd::Logger>::Get()->GetLogger();
        if (logger) {
            // Remove DefaultSink (which logs to stdout and would corrupt CLI JSON output)
            logger->sinks().clear();
            logger->sinks().push_back(std::make_shared<CaptureSink>());
            logger->set_level(spdlog::level::info);
        }
    });
}

struct ScopedLogCapture {
    std::vector<CapturedLog> logs;
    std::vector<CapturedLog>* prev;

    ScopedLogCapture() : prev(g_tls_logs) {
        ensure_silent_libmmd_logger();
        g_tls_logs = &logs;
    }

    ~ScopedLogCapture() {
        g_tls_logs = prev;
    }

    std::vector<std::string> warnings_only() const {
        std::vector<std::string> out;
        for (const auto& entry : logs) {
            if (entry.level >= static_cast<int>(spdlog::level::warn)) {
                out.push_back(entry.message);
            }
        }
        return out;
    }

    std::string last_message(const char* fallback) const {
        if (logs.empty()) {
            return std::string(fallback);
        }
        return logs.back().message;
    }
};

char* alloc_c_string(const std::string& src, size_t* out_len) {
    char* buf = static_cast<char*>(std::malloc(src.size() + 1));
    if (!buf) {
        return nullptr;
    }
    if (!src.empty()) {
        std::memcpy(buf, src.data(), src.size());
    }
    buf[src.size()] = '\0';
    if (out_len) {
        *out_len = src.size();
    }
    return buf;
}

void set_error(char** out_error, const std::string& msg) {
    if (out_error) {
        *out_error = alloc_c_string(msg, nullptr);
    }
}

std::string bytes_to_hex(const uint8_t* data, size_t len) {
    static constexpr char kHex[] = "0123456789abcdef";
    std::string out;
    out.reserve(len * 2);
    for (size_t i = 0; i < len; ++i) {
        uint8_t b = data[i];
        out.push_back(kHex[b >> 4]);
        out.push_back(kHex[b & 0x0F]);
    }
    return out;
}

template <size_t Size>
std::string mmd_string_raw_bytes(const libmmd::MMDFileString<Size>& s) {
    size_t len = 0;
    while (len < Size && s.m_buffer[len] != '\0') {
        ++len;
    }
    return std::string(s.m_buffer, len);
}

// Validate a UTF-8 sequence starting at s[i] and return byte length (1..4) or 0 if invalid.
size_t valid_utf8_len(const std::string& s, size_t i) {
    const uint8_t c0 = static_cast<uint8_t>(s[i]);
    if (c0 < 0x80) return 1;
    if ((c0 & 0xE0) == 0xC0) {
        if (i + 1 >= s.size()) return 0;
        const uint8_t c1 = static_cast<uint8_t>(s[i + 1]);
        if ((c1 & 0xC0) != 0x80) return 0;
        const uint32_t cp = ((c0 & 0x1F) << 6) | (c1 & 0x3F);
        return cp >= 0x80 ? 2 : 0;
    }
    if ((c0 & 0xF0) == 0xE0) {
        if (i + 2 >= s.size()) return 0;
        const uint8_t c1 = static_cast<uint8_t>(s[i + 1]);
        const uint8_t c2 = static_cast<uint8_t>(s[i + 2]);
        if ((c1 & 0xC0) != 0x80 || (c2 & 0xC0) != 0x80) return 0;
        const uint32_t cp = ((c0 & 0x0F) << 12) | ((c1 & 0x3F) << 6) | (c2 & 0x3F);
        if (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF)) return 0;
        return 3;
    }
    if ((c0 & 0xF8) == 0xF0) {
        if (i + 3 >= s.size()) return 0;
        const uint8_t c1 = static_cast<uint8_t>(s[i + 1]);
        const uint8_t c2 = static_cast<uint8_t>(s[i + 2]);
        const uint8_t c3 = static_cast<uint8_t>(s[i + 3]);
        if ((c1 & 0xC0) != 0x80 || (c2 & 0xC0) != 0x80 || (c3 & 0xC0) != 0x80) return 0;
        const uint32_t cp = ((c0 & 0x07) << 18) | ((c1 & 0x3F) << 12) | ((c2 & 0x3F) << 6) | (c3 & 0x3F);
        if (cp < 0x10000 || cp > 0x10FFFF) return 0;
        return 4;
    }
    return 0;
}

class JsonWriter {
public:
    std::string buf;

    JsonWriter() { buf.reserve(4096); }

    void raw(const char* s) { buf.append(s); }
    void comma() { buf.push_back(','); }

    void key(const char* k) {
        str(k);
        buf.push_back(':');
    }

    void str(const std::string& s) {
        buf.push_back('"');
        size_t i = 0;
        while (i < s.size()) {
            const uint8_t c = static_cast<uint8_t>(s[i]);
            switch (c) {
            case '"': buf.append("\\\""); ++i; break;
            case '\\': buf.append("\\\\"); ++i; break;
            case '\b': buf.append("\\b"); ++i; break;
            case '\f': buf.append("\\f"); ++i; break;
            case '\n': buf.append("\\n"); ++i; break;
            case '\r': buf.append("\\r"); ++i; break;
            case '\t': buf.append("\\t"); ++i; break;
            default:
                if (c < 0x20) {
                    char esc[8];
                    std::snprintf(esc, sizeof(esc), "\\u%04x", static_cast<unsigned>(c));
                    buf.append(esc);
                    ++i;
                } else if (c < 0x80) {
                    buf.push_back(static_cast<char>(c));
                    ++i;
                } else {
                    const size_t seq_len = valid_utf8_len(s, i);
                    if (seq_len > 0) {
                        buf.append(s, i, seq_len);
                        i += seq_len;
                    } else {
                        buf.append("\\ufffd");
                        ++i;
                    }
                }
                break;
            }
        }
        buf.push_back('"');
    }

    void u64(uint64_t v) { buf.append(std::to_string(v)); }
    void i64(int64_t v) { buf.append(std::to_string(v)); }
    void boolean(bool v) { buf.append(v ? "true" : "false"); }

    void f64(double v) {
        char tmp[64];
        std::snprintf(tmp, sizeof(tmp), "%.6g", v);
        buf.append(tmp);
    }

    void str_array(const std::vector<std::string>& items) {
        buf.push_back('[');
        for (size_t i = 0; i < items.size(); ++i) {
            if (i > 0) buf.push_back(',');
            str(items[i]);
        }
        buf.push_back(']');
    }
};

const char* pmx_morph_type_name(libmmd::PMXMorphType t) {
    switch (t) {
    case libmmd::PMXMorphType::Group: return "group";
    case libmmd::PMXMorphType::Position: return "vertex";
    case libmmd::PMXMorphType::Bone: return "bone";
    case libmmd::PMXMorphType::UV: return "uv";
    case libmmd::PMXMorphType::AddUV1: return "addUv1";
    case libmmd::PMXMorphType::AddUV2: return "addUv2";
    case libmmd::PMXMorphType::AddUV3: return "addUv3";
    case libmmd::PMXMorphType::AddUV4: return "addUv4";
    case libmmd::PMXMorphType::Material: return "material";
    case libmmd::PMXMorphType::Flip: return "flip";
    case libmmd::PMXMorphType::Impluse: return "impulse";
    default: return "unknown";
    }
}

size_t pmx_morph_element_count(const libmmd::PMXFileMorph& m) {
    switch (m.m_morphType) {
    case libmmd::PMXMorphType::Group: return m.m_groupMorph.size();
    case libmmd::PMXMorphType::Position: return m.m_positionMorph.size();
    case libmmd::PMXMorphType::Bone: return m.m_boneMorph.size();
    case libmmd::PMXMorphType::UV:
    case libmmd::PMXMorphType::AddUV1:
    case libmmd::PMXMorphType::AddUV2:
    case libmmd::PMXMorphType::AddUV3:
    case libmmd::PMXMorphType::AddUV4: return m.m_uvMorph.size();
    case libmmd::PMXMorphType::Material: return m.m_materialMorph.size();
    case libmmd::PMXMorphType::Flip: return m.m_flipMorph.size();
    case libmmd::PMXMorphType::Impluse: return m.m_impulseMorph.size();
    default: return 0;
    }
}

const char* pmd_morph_type_name(libmmd::PMDMorph::MorphType t) {
    switch (t) {
    case libmmd::PMDMorph::Base: return "base";
    case libmmd::PMDMorph::Eyebrow: return "eyebrow";
    case libmmd::PMDMorph::Eye: return "eye";
    case libmmd::PMDMorph::Rip: return "lip";
    case libmmd::PMDMorph::Other: return "other";
    default: return "unknown";
    }
}

struct TrackAgg {
    std::string utf8_name;
    std::string raw_bytes;
    uint64_t count = 0;
    uint32_t frame_min = std::numeric_limits<uint32_t>::max();
    uint32_t frame_max = 0;
};

} // namespace

extern "C" {

int mmd_bridge_analyze_pmx(
    const uint8_t* data,
    size_t size,
    char** out_json,
    size_t* out_len,
    char** out_error
) {
    if (!data || size == 0 || !out_json || !out_len) {
        set_error(out_error, "Invalid null or empty input buffer");
        return MMD_BRIDGE_INVALID_ARG;
    }
    *out_json = nullptr;
    *out_len = 0;
    if (out_error) *out_error = nullptr;

    try {
        ScopedLogCapture capture;
        libmmd::PMXFile pmx;
        std::string parse_err;
        if (!libmmd::ReadPMXFile(&pmx, data, size, &parse_err)) {
            if (parse_err.empty()) {
                parse_err = capture.last_message("libMMD ReadPMXFile returned false");
            }
            set_error(out_error, parse_err);
            return MMD_BRIDGE_PARSE_ERROR;
        }

        size_t ik_count = 0;
        for (const auto& b : pmx.m_bones) {
            if ((static_cast<uint16_t>(b.m_boneFlag) &
                 static_cast<uint16_t>(libmmd::PMXBoneFlags::IK)) != 0) {
                ++ik_count;
            }
        }

        JsonWriter j;
        j.raw("{");
        j.key("version"); j.f64(static_cast<double>(pmx.m_header.m_version)); j.comma();
        j.key("encoding"); j.str(pmx.m_header.m_encode == 0 ? "utf16le" : "utf8"); j.comma();
        j.key("modelNameJp"); j.str(pmx.m_info.m_modelName); j.comma();
        j.key("modelNameEn"); j.str(pmx.m_info.m_englishModelName); j.comma();
        j.key("comment"); j.str(pmx.m_info.m_comment); j.comma();
        j.key("commentEn"); j.str(pmx.m_info.m_englishComment); j.comma();
        j.key("vertexCount"); j.u64(pmx.m_vertices.size()); j.comma();
        j.key("faceCount"); j.u64(pmx.m_faces.size()); j.comma();
        j.key("materialCount"); j.u64(pmx.m_materials.size()); j.comma();

        j.key("texturePaths");
        j.raw("[");
        for (size_t i = 0; i < pmx.m_textures.size(); ++i) {
            if (i > 0) j.comma();
            j.str(pmx.m_textures[i].m_textureName);
        }
        j.raw("]"); j.comma();

        j.key("materials");
        j.raw("[");
        for (size_t i = 0; i < pmx.m_materials.size(); ++i) {
            if (i > 0) j.comma();
            const auto& m = pmx.m_materials[i];
            j.raw("{");
            j.key("index"); j.u64(i); j.comma();
            j.key("nameJp"); j.str(m.m_name); j.comma();
            j.key("nameEn"); j.str(m.m_englishName); j.comma();
            j.key("faceCount"); j.u64(m.m_numFaceVertices > 0 ? static_cast<uint64_t>(m.m_numFaceVertices / 3) : 0); j.comma();
            j.key("textureIndex"); j.i64(m.m_textureIndex); j.comma();
            j.key("sphereTextureIndex"); j.i64(m.m_sphereTextureIndex); j.comma();
            j.key("toonMode"); j.u64(static_cast<uint8_t>(m.m_toonMode)); j.comma();
            j.key("toonTextureIndex"); j.i64(m.m_toonTextureIndex);
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("boneCount"); j.u64(pmx.m_bones.size()); j.comma();
        j.key("ikCount"); j.u64(ik_count); j.comma();
        j.key("bones");
        j.raw("[");
        for (size_t i = 0; i < pmx.m_bones.size(); ++i) {
            if (i > 0) j.comma();
            const auto& b = pmx.m_bones[i];
            const uint16_t flags = static_cast<uint16_t>(b.m_boneFlag);
            const bool is_ik = (flags & static_cast<uint16_t>(libmmd::PMXBoneFlags::IK)) != 0;
            j.raw("{");
            j.key("index"); j.u64(i); j.comma();
            j.key("nameJp"); j.str(b.m_name); j.comma();
            j.key("nameEn"); j.str(b.m_englishName); j.comma();
            j.key("rawBytesHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(b.m_name.data()), b.m_name.size())); j.comma();
            j.key("parentIndex"); j.i64(b.m_parentBoneIndex); j.comma();
            j.key("deformDepth"); j.i64(b.m_deformDepth); j.comma();
            j.key("flags"); j.u64(flags); j.comma();
            j.key("isIk"); j.boolean(is_ik); j.comma();
            j.key("ikLinkCount"); j.u64(b.m_ikLinks.size());
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("morphCount"); j.u64(pmx.m_morphs.size()); j.comma();
        j.key("morphs");
        j.raw("[");
        for (size_t i = 0; i < pmx.m_morphs.size(); ++i) {
            if (i > 0) j.comma();
            const auto& m = pmx.m_morphs[i];
            j.raw("{");
            j.key("index"); j.u64(i); j.comma();
            j.key("nameJp"); j.str(m.m_name); j.comma();
            j.key("nameEn"); j.str(m.m_englishName); j.comma();
            j.key("rawBytesHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(m.m_name.data()), m.m_name.size())); j.comma();
            j.key("panel"); j.u64(m.m_controlPanel); j.comma();
            j.key("morphType"); j.str(pmx_morph_type_name(m.m_morphType)); j.comma();
            j.key("elementCount"); j.u64(pmx_morph_element_count(m));
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("displayFrameCount"); j.u64(pmx.m_displayFrames.size()); j.comma();
        j.key("rigidBodyCount"); j.u64(pmx.m_rigidbodies.size()); j.comma();
        j.key("jointCount"); j.u64(pmx.m_joints.size()); j.comma();
        j.key("softBodyCount"); j.u64(pmx.m_softbodies.size()); j.comma();
        j.key("libmmdLogs"); j.str_array(capture.warnings_only());
        j.raw("}");

        *out_json = alloc_c_string(j.buf, out_len);
        if (!*out_json) {
            set_error(out_error, "Out of memory allocating PMX JSON response");
            return MMD_BRIDGE_OOM;
        }
        return MMD_BRIDGE_OK;
    } catch (const std::bad_alloc& e) {
        set_error(out_error, std::string("OOM while parsing PMX: ") + e.what());
        return MMD_BRIDGE_OOM;
    } catch (const std::exception& e) {
        set_error(out_error, std::string("C++ exception while parsing PMX: ") + e.what());
        return MMD_BRIDGE_EXCEPTION;
    } catch (...) {
        set_error(out_error, "Unknown C++ exception while parsing PMX");
        return MMD_BRIDGE_EXCEPTION;
    }
}

int mmd_bridge_analyze_vmd(
    const uint8_t* data,
    size_t size,
    char** out_json,
    size_t* out_len,
    char** out_error
) {
    if (!data || size == 0 || !out_json || !out_len) {
        set_error(out_error, "Invalid null or empty input buffer");
        return MMD_BRIDGE_INVALID_ARG;
    }
    *out_json = nullptr;
    *out_len = 0;
    if (out_error) *out_error = nullptr;

    try {
        ScopedLogCapture capture;
        libmmd::VMDFile vmd;
        if (!libmmd::ReadVMDFile(&vmd, data, size)) {
            set_error(out_error, capture.last_message("libMMD ReadVMDFile returned false"));
            return MMD_BRIDGE_PARSE_ERROR;
        }

        bool has_frames = false;
        uint32_t frame_min = std::numeric_limits<uint32_t>::max();
        uint32_t frame_max = 0;
        auto observe_frame = [&](uint32_t f) {
            has_frames = true;
            if (f < frame_min) frame_min = f;
            if (f > frame_max) frame_max = f;
        };

        std::vector<TrackAgg> bone_tracks;
        std::unordered_map<std::string, size_t> bone_idx;
        for (const auto& m : vmd.m_motions) {
            observe_frame(m.m_frame);
            const std::string raw = mmd_string_raw_bytes(m.m_boneName);
            auto it = bone_idx.find(raw);
            if (it == bone_idx.end()) {
                size_t idx = bone_tracks.size();
                bone_idx.emplace(raw, idx);
                TrackAgg agg;
                agg.utf8_name = m.m_boneName.ToUtf8String();
                agg.raw_bytes = raw;
                agg.count = 1;
                agg.frame_min = m.m_frame;
                agg.frame_max = m.m_frame;
                bone_tracks.push_back(std::move(agg));
            } else {
                auto& agg = bone_tracks[it->second];
                agg.count += 1;
                if (m.m_frame < agg.frame_min) agg.frame_min = m.m_frame;
                if (m.m_frame > agg.frame_max) agg.frame_max = m.m_frame;
            }
        }

        std::vector<TrackAgg> morph_tracks;
        std::unordered_map<std::string, size_t> morph_idx;
        for (const auto& m : vmd.m_morphs) {
            observe_frame(m.m_frame);
            const std::string raw = mmd_string_raw_bytes(m.m_blendShapeName);
            auto it = morph_idx.find(raw);
            if (it == morph_idx.end()) {
                size_t idx = morph_tracks.size();
                morph_idx.emplace(raw, idx);
                TrackAgg agg;
                agg.utf8_name = m.m_blendShapeName.ToUtf8String();
                agg.raw_bytes = raw;
                agg.count = 1;
                agg.frame_min = m.m_frame;
                agg.frame_max = m.m_frame;
                morph_tracks.push_back(std::move(agg));
            } else {
                auto& agg = morph_tracks[it->second];
                agg.count += 1;
                if (m.m_frame < agg.frame_min) agg.frame_min = m.m_frame;
                if (m.m_frame > agg.frame_max) agg.frame_max = m.m_frame;
            }
        }

        for (const auto& c : vmd.m_cameras) observe_frame(c.m_frame);
        for (const auto& l : vmd.m_lights) observe_frame(l.m_frame);
        for (const auto& s : vmd.m_shadows) observe_frame(s.m_frame);

        std::vector<std::pair<std::string, std::string>> unique_iks;
        std::unordered_map<std::string, bool> ik_seen;
        for (const auto& ik : vmd.m_iks) {
            observe_frame(ik.m_frame);
            for (const auto& info : ik.m_ikInfos) {
                const std::string raw = mmd_string_raw_bytes(info.m_name);
                if (ik_seen.emplace(raw, true).second) {
                    unique_iks.emplace_back(info.m_name.ToUtf8String(), raw);
                }
            }
        }

        const std::string header_text = vmd.m_header.m_header.ToString();
        const std::string target_raw = mmd_string_raw_bytes(vmd.m_header.m_modelName);
        const std::string target_utf8 = vmd.m_header.m_modelName.ToUtf8String();

        JsonWriter j;
        j.raw("{");
        j.key("headerText"); j.str(header_text); j.comma();
        j.key("version"); j.str(header_text == "Vocaloid Motion Data 0002" ? "v2" : "v1"); j.comma();
        j.key("targetModelName"); j.str(target_utf8); j.comma();
        j.key("targetModelNameRawHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(target_raw.data()), target_raw.size())); j.comma();
        j.key("hasFrames"); j.boolean(has_frames); j.comma();
        if (has_frames) {
            j.key("frameMin"); j.u64(frame_min); j.comma();
            j.key("frameMax"); j.u64(frame_max); j.comma();
        } else {
            j.key("frameMin"); j.raw("null"); j.comma();
            j.key("frameMax"); j.raw("null"); j.comma();
        }
        j.key("boneKeyframeCount"); j.u64(vmd.m_motions.size()); j.comma();
        j.key("morphKeyframeCount"); j.u64(vmd.m_morphs.size()); j.comma();
        j.key("cameraKeyframeCount"); j.u64(vmd.m_cameras.size()); j.comma();
        j.key("lightKeyframeCount"); j.u64(vmd.m_lights.size()); j.comma();
        j.key("shadowKeyframeCount"); j.u64(vmd.m_shadows.size()); j.comma();
        j.key("ikKeyframeCount"); j.u64(vmd.m_iks.size()); j.comma();

        j.key("boneTracks");
        j.raw("[");
        for (size_t i = 0; i < bone_tracks.size(); ++i) {
            if (i > 0) j.comma();
            const auto& t = bone_tracks[i];
            j.raw("{");
            j.key("name"); j.str(t.utf8_name); j.comma();
            j.key("rawBytesHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(t.raw_bytes.data()), t.raw_bytes.size())); j.comma();
            j.key("rawByteLen"); j.u64(t.raw_bytes.size()); j.comma();
            j.key("keyframeCount"); j.u64(t.count); j.comma();
            j.key("frameMin"); j.u64(t.frame_min); j.comma();
            j.key("frameMax"); j.u64(t.frame_max);
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("morphTracks");
        j.raw("[");
        for (size_t i = 0; i < morph_tracks.size(); ++i) {
            if (i > 0) j.comma();
            const auto& t = morph_tracks[i];
            j.raw("{");
            j.key("name"); j.str(t.utf8_name); j.comma();
            j.key("rawBytesHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(t.raw_bytes.data()), t.raw_bytes.size())); j.comma();
            j.key("rawByteLen"); j.u64(t.raw_bytes.size()); j.comma();
            j.key("keyframeCount"); j.u64(t.count); j.comma();
            j.key("frameMin"); j.u64(t.frame_min); j.comma();
            j.key("frameMax"); j.u64(t.frame_max);
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("ikTracks");
        j.raw("[");
        for (size_t i = 0; i < unique_iks.size(); ++i) {
            if (i > 0) j.comma();
            j.raw("{");
            j.key("name"); j.str(unique_iks[i].first); j.comma();
            j.key("rawBytesHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(unique_iks[i].second.data()), unique_iks[i].second.size()));
            j.raw("}");
        }
        j.raw("]"); j.comma();

        j.key("libmmdLogs"); j.str_array(capture.warnings_only());
        j.raw("}");

        *out_json = alloc_c_string(j.buf, out_len);
        if (!*out_json) {
            set_error(out_error, "Out of memory allocating VMD JSON response");
            return MMD_BRIDGE_OOM;
        }
        return MMD_BRIDGE_OK;
    } catch (const std::bad_alloc& e) {
        set_error(out_error, std::string("OOM while parsing VMD: ") + e.what());
        return MMD_BRIDGE_OOM;
    } catch (const std::exception& e) {
        set_error(out_error, std::string("C++ exception while parsing VMD: ") + e.what());
        return MMD_BRIDGE_EXCEPTION;
    } catch (...) {
        set_error(out_error, "Unknown C++ exception while parsing VMD");
        return MMD_BRIDGE_EXCEPTION;
    }
}

int mmd_bridge_analyze_pmd_file(
    const char* utf8_path,
    char** out_json,
    size_t* out_len,
    char** out_error
) {
    if (!utf8_path || utf8_path[0] == '\0' || !out_json || !out_len) {
        set_error(out_error, "Invalid null or empty PMD path");
        return MMD_BRIDGE_INVALID_ARG;
    }
    *out_json = nullptr;
    *out_len = 0;
    if (out_error) *out_error = nullptr;

    try {
        ScopedLogCapture capture;
        libmmd::PMDFile pmd;
        if (!libmmd::ReadPMDFile(&pmd, utf8_path)) {
            set_error(out_error, capture.last_message("libMMD ReadPMDFile returned false"));
            return MMD_BRIDGE_PARSE_ERROR;
        }

        const std::string model_raw = mmd_string_raw_bytes(pmd.m_header.m_modelName);
        JsonWriter j;
        j.raw("{");
        j.key("version"); j.f64(static_cast<double>(pmd.m_header.m_version)); j.comma();
        j.key("modelNameJp"); j.str(pmd.m_header.m_modelName.ToUtf8String()); j.comma();
        j.key("modelNameRawHex"); j.str(bytes_to_hex(reinterpret_cast<const uint8_t*>(model_raw.data()), model_raw.size())); j.comma();
        j.key("modelNameEn"); j.str(pmd.m_header.m_haveEnglishNameExt ? pmd.m_header.m_englishModelNameExt.ToUtf8String() : ""); j.comma();
        j.key("comment"); j.str(pmd.m_header.m_comment.ToUtf8String()); j.comma();
        j.key("vertexCount"); j.u64(pmd.m_vertices.size()); j.comma();
        j.key("faceCount"); j.u64(pmd.m_faces.size()); j.comma();
        j.key("materialCount"); j.u64(pmd.m_materials.size()); j.comma();

        j.key("texturePaths");
        j.raw("[");
        for (size_t i = 0; i < pmd.m_materials.size(); ++i) {
            if (i > 0) j.comma();
            j.str(pmd.m_materials[i].m_textureName.ToUtf8String());
        }
        j.raw("]"); j.comma();

        j.key("boneCount"); j.u64(pmd.m_bones.size()); j.comma();
        j.key("boneNames");
        j.raw("[");
        for (size_t i = 0; i < pmd.m_bones.size(); ++i) {
            if (i > 0) j.comma();
            j.str(pmd.m_bones[i].m_boneName.ToUtf8String());
        }
        j.raw("]"); j.comma();

        j.key("ikCount"); j.u64(pmd.m_iks.size()); j.comma();
        j.key("morphCount"); j.u64(pmd.m_morphs.size()); j.comma();
        j.key("morphNames");
        j.raw("[");
        for (size_t i = 0; i < pmd.m_morphs.size(); ++i) {
            if (i > 0) j.comma();
            j.str(pmd.m_morphs[i].m_morphName.ToUtf8String());
        }
        j.raw("]"); j.comma();

        j.key("morphTypes");
        j.raw("[");
        for (size_t i = 0; i < pmd.m_morphs.size(); ++i) {
            if (i > 0) j.comma();
            j.str(pmd_morph_type_name(pmd.m_morphs[i].m_morphType));
        }
        j.raw("]"); j.comma();

        j.key("rigidBodyCount"); j.u64(pmd.m_rigidBodies.size()); j.comma();
        j.key("jointCount"); j.u64(pmd.m_joints.size()); j.comma();
        j.key("libmmdLogs"); j.str_array(capture.warnings_only());
        j.raw("}");

        *out_json = alloc_c_string(j.buf, out_len);
        if (!*out_json) {
            set_error(out_error, "Out of memory allocating PMD JSON response");
            return MMD_BRIDGE_OOM;
        }
        return MMD_BRIDGE_OK;
    } catch (const std::bad_alloc& e) {
        set_error(out_error, std::string("OOM while parsing PMD: ") + e.what());
        return MMD_BRIDGE_OOM;
    } catch (const std::exception& e) {
        set_error(out_error, std::string("C++ exception while parsing PMD: ") + e.what());
        return MMD_BRIDGE_EXCEPTION;
    } catch (...) {
        set_error(out_error, "Unknown C++ exception while parsing PMD");
        return MMD_BRIDGE_EXCEPTION;
    }
}

int mmd_bridge_analyze_vpd_file(
    const char* utf8_path,
    char** out_json,
    size_t* out_len,
    char** out_error
) {
    if (!utf8_path || utf8_path[0] == '\0' || !out_json || !out_len) {
        set_error(out_error, "Invalid null or empty VPD path");
        return MMD_BRIDGE_INVALID_ARG;
    }
    *out_json = nullptr;
    *out_len = 0;
    if (out_error) *out_error = nullptr;

    try {
        ScopedLogCapture capture;
        libmmd::VPDFile vpd;
        if (!libmmd::ReadVPDFile(&vpd, utf8_path)) {
            set_error(out_error, capture.last_message("libMMD ReadVPDFile returned false"));
            return MMD_BRIDGE_PARSE_ERROR;
        }

        JsonWriter j;
        j.raw("{");
        j.key("isPose"); j.boolean(true); j.comma();
        j.key("boneCount"); j.u64(vpd.m_bones.size()); j.comma();
        j.key("morphCount"); j.u64(vpd.m_morphs.size()); j.comma();
        j.key("boneNames");
        j.raw("[");
        for (size_t i = 0; i < vpd.m_bones.size(); ++i) {
            if (i > 0) j.comma();
            j.str(vpd.m_bones[i].m_boneName);
        }
        j.raw("]"); j.comma();
        j.key("morphNames");
        j.raw("[");
        for (size_t i = 0; i < vpd.m_morphs.size(); ++i) {
            if (i > 0) j.comma();
            j.str(vpd.m_morphs[i].m_morphName);
        }
        j.raw("]"); j.comma();
        j.key("libmmdLogs"); j.str_array(capture.warnings_only());
        j.raw("}");

        *out_json = alloc_c_string(j.buf, out_len);
        if (!*out_json) {
            set_error(out_error, "Out of memory allocating VPD JSON response");
            return MMD_BRIDGE_OOM;
        }
        return MMD_BRIDGE_OK;
    } catch (const std::bad_alloc& e) {
        set_error(out_error, std::string("OOM while parsing VPD: ") + e.what());
        return MMD_BRIDGE_OOM;
    } catch (const std::exception& e) {
        set_error(out_error, std::string("C++ exception while parsing VPD: ") + e.what());
        return MMD_BRIDGE_EXCEPTION;
    } catch (...) {
        set_error(out_error, "Unknown C++ exception while parsing VPD");
        return MMD_BRIDGE_EXCEPTION;
    }
}

void mmd_bridge_free_string(char* ptr) {
    std::free(ptr);
}

} // extern "C"
