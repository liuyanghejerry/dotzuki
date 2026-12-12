#include <jni.h>
#include <android/bitmap.h>
#include <cstring>

#include <algorithm>
#include <array>
#include <cstdint>
#include <mutex>
#include <shared_mutex>
#include <string>
#include <vector>

#include "dotzuki_runner_mobile.h"
#include "dotzuki_touch.hpp"

namespace {
constexpr uint32_t MOBILE_ABI_VERSION = 1;
std::mutex game_mutex;
std::shared_mutex runner_lifetime_mutex;
DotzukiMobileRunner *runner = nullptr;
// Called only on the UI thread, independently of the game/audio locks.
dotzuki::touch::Controller touch;
dotzuki::touch::GameTap game_tap;
dotzuki::touch::Rect scene;

jbyteArray bytes_to_array(JNIEnv *env, const uint8_t *bytes, size_t length) {
    auto result = env->NewByteArray(static_cast<jsize>(length));
    if (result != nullptr && length > 0) {
        env->SetByteArrayRegion(
            result, 0, static_cast<jsize>(length), reinterpret_cast<const jbyte *>(bytes));
    }
    return result;
}
}  // namespace

extern "C" JNIEXPORT void JNICALL
Java_com_dotzuki_player_NativeBridge_touchConfigure(
    JNIEnv *, jobject, jfloat x, jfloat y, jfloat w, jfloat h,
    jfloat scale, jfloat inset, jfloat lift, jboolean mirrored, jboolean floating, jfloat viewport_height) {
    dotzuki::touch::Options options;
    options.scale = scale; options.inset = inset; options.lift = lift;
    options.mirrored = mirrored; options.floating = floating;
    game_tap.reset();
    touch.layout({x, y, w, h}, options, viewport_height);
}

extern "C" JNIEXPORT jfloatArray JNICALL
Java_com_dotzuki_player_NativeBridge_touchLayout(JNIEnv *env, jobject) {
    const auto visuals = touch.visuals();
    std::array<jfloat, visuals.size() * 5> data;
    size_t i = 0;
    for (const auto &control : visuals) {
        data[i++] = static_cast<float>(control.id);
        data[i++] = control.bounds.x; data[i++] = control.bounds.y;
        data[i++] = control.bounds.w; data[i++] = control.bounds.h;
    }
    auto result = env->NewFloatArray(data.size());
    if (result) env->SetFloatArrayRegion(result, 0, data.size(), data.data());
    return result;
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_touchEvent(
    JNIEnv *, jobject, jint kind, jint id, jfloat x, jfloat y) {
    const bool tap = game_tap.event(kind, id, x, y, scene.w <= 0 || !scene.contains(x, y) || touch.accepts(x, y));
    const bool settings = touch.event(kind, id, x, y);
    return touch.bits() | (settings ? 256 : 0) | (tap ? 512 : 0);
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_abiVersion(JNIEnv *, jobject) {
    return static_cast<jint>(dotzuki_mobile_abi_version());
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_create(
    JNIEnv *env, jobject, jbyteArray pack_array, jbyteArray save_array) {
    if (pack_array == nullptr || dotzuki_mobile_abi_version() != MOBILE_ABI_VERSION) {
        return JNI_FALSE;
    }
    const jsize pack_length = env->GetArrayLength(pack_array);
    jbyte *pack = env->GetByteArrayElements(pack_array, nullptr);
    jbyte *save = nullptr;
    jsize save_length = 0;
    if (save_array != nullptr) {
        save_length = env->GetArrayLength(save_array);
        save = env->GetByteArrayElements(save_array, nullptr);
    }
    std::lock_guard<std::mutex> lock(game_mutex);
    std::unique_lock<std::shared_mutex> lifetime_lock(runner_lifetime_mutex);
    if (runner != nullptr) {
        dotzuki_mobile_destroy(runner);
    }
    runner = dotzuki_mobile_create(
        reinterpret_cast<const uint8_t *>(pack), static_cast<size_t>(pack_length),
        reinterpret_cast<const uint8_t *>(save), static_cast<size_t>(save_length));
    if (save != nullptr) env->ReleaseByteArrayElements(save_array, save, JNI_ABORT);
    env->ReleaseByteArrayElements(pack_array, pack, JNI_ABORT);
    return runner == nullptr ? JNI_FALSE : JNI_TRUE;
}

extern "C" JNIEXPORT void JNICALL
Java_com_dotzuki_player_NativeBridge_destroy(JNIEnv *, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    std::unique_lock<std::shared_mutex> lifetime_lock(runner_lifetime_mutex);
    if (runner != nullptr) {
        dotzuki_mobile_destroy(runner);
        runner = nullptr;
    }
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_width(JNIEnv *, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner == nullptr ? 0 : static_cast<jint>(dotzuki_mobile_width(runner));
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_height(JNIEnv *, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner == nullptr ? 0 : static_cast<jint>(dotzuki_mobile_height(runner));
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_frameLength(JNIEnv *, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner == nullptr ? 0 : static_cast<jint>(dotzuki_mobile_frame_len(runner));
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_tick(JNIEnv *, jobject, jint input_bits) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner != nullptr && dotzuki_mobile_tick(
        runner, touch.sample(static_cast<uint8_t>(input_bits)));
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_updateBitmap(
    JNIEnv *env, jobject, jobject bitmap, jintArray bounds, jboolean full) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (!runner || !bitmap || !bounds || env->GetArrayLength(bounds) < 4) return false;
    DotzukiFrameRect rect{};
    const size_t needed = dotzuki_mobile_copy_frame_update(runner, &rect, nullptr, 0, full);
    if (!needed) return false;
    AndroidBitmapInfo info{};
    if (AndroidBitmap_getInfo(env, bitmap, &info) != ANDROID_BITMAP_RESULT_SUCCESS ||
        info.format != ANDROID_BITMAP_FORMAT_RGBA_8888 ||
        info.width != dotzuki_mobile_width(runner) || info.height != dotzuki_mobile_height(runner)) return false;
    void *pixels = nullptr;
    if (AndroidBitmap_lockPixels(env, bitmap, &pixels) != ANDROID_BITMAP_RESULT_SUCCESS) return false;
    auto *dest = static_cast<uint8_t *>(pixels) + rect.y * info.stride + rect.x * 4;
    const size_t rowBytes = rect.width * 4;
    size_t copied;
    if (rowBytes == info.stride) {
        copied = dotzuki_mobile_copy_frame_update(runner, &rect, dest, needed, full);
    } else {
        static std::vector<uint8_t> patch;
        patch.resize(needed);
        copied = dotzuki_mobile_copy_frame_update(runner, &rect, patch.data(), needed, full);
        if (copied == needed) {
            for (uint32_t y = 0; y < rect.height; ++y)
                std::memcpy(dest + y * info.stride, patch.data() + y * rowBytes, rowBytes);
        }
    }
    AndroidBitmap_unlockPixels(env, bitmap);
    if (copied != needed) return false;
    const jint area[] = {static_cast<jint>(rect.x), static_cast<jint>(rect.y),
        static_cast<jint>(rect.width), static_cast<jint>(rect.height)};
    env->SetIntArrayRegion(bounds, 0, 4, area);
    return true;
}

extern "C" JNIEXPORT jint JNICALL
Java_com_dotzuki_player_NativeBridge_audioFill(
    JNIEnv *env, jobject, jfloatArray output_array, jint frames) {
    if (output_array == nullptr || frames <= 0) return 0;
    const jsize sample_count = env->GetArrayLength(output_array);
    const uint32_t requested = std::min<uint32_t>(
        static_cast<uint32_t>(frames), static_cast<uint32_t>(sample_count / 2));
    jfloat *output = env->GetFloatArrayElements(output_array, nullptr);
    // The audio ring may run concurrently with tick, but the runner handle must
    // remain alive until this callback finishes.
    std::shared_lock<std::shared_mutex> lifetime_lock(runner_lifetime_mutex);
    const uint32_t written = runner == nullptr ? 0 :
        dotzuki_mobile_audio_fill(runner, output, requested);
    std::fill(output + static_cast<size_t>(written) * 2, output + sample_count, 0.0f);
    env->ReleaseFloatArrayElements(output_array, output, 0);
    return static_cast<jint>(written);
}

extern "C" JNIEXPORT jbyteArray JNICALL
Java_com_dotzuki_player_NativeBridge_exportSave(JNIEnv *env, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (runner == nullptr) return nullptr;
    const size_t length = dotzuki_mobile_export_save(runner, nullptr, 0);
    if (length == 0) return nullptr;
    std::vector<uint8_t> bytes(length);
    if (dotzuki_mobile_export_save(runner, bytes.data(), bytes.size()) != length) return nullptr;
    return bytes_to_array(env, bytes.data(), bytes.size());
}

extern "C" JNIEXPORT jstring JNICALL
Java_com_dotzuki_player_NativeBridge_lastError(JNIEnv *env, jobject) {
    const size_t length = dotzuki_mobile_last_error(nullptr, 0);
    if (length == 0) return env->NewStringUTF("");
    std::vector<uint8_t> bytes(length);
    dotzuki_mobile_last_error(bytes.data(), bytes.size());
    std::string message(bytes.begin(), bytes.end());
    return env->NewStringUTF(message.c_str());
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_pointerClick(JNIEnv *, jobject, jfloat x, jfloat y) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner != nullptr && dotzuki_mobile_pointer_click(runner, x, y);
}
extern "C" JNIEXPORT void JNICALL
Java_com_dotzuki_player_NativeBridge_cancelPointer(JNIEnv *, jobject) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (runner) dotzuki_mobile_cancel_pointer_input(runner);
}

extern "C" JNIEXPORT jfloatArray JNICALL
Java_com_dotzuki_player_NativeBridge_regions(JNIEnv *env, jobject, jfloatArray geometry) {
    const auto count = env->GetArrayLength(geometry);
    if (count != 7 && count != 11 && count != 15) return nullptr;
    float input[15], output[12];
    env->GetFloatArrayRegion(geometry, 0, count, input);
    if (!dotzuki_mobile_touch_layout(input, count, output)) return nullptr;
    scene = output[5] > output[1] + output[3] + 0.5f
        ? dotzuki::touch::Rect{} : dotzuki::touch::Rect{output[0], output[1], output[2], output[3]};
    auto result = env->NewFloatArray(12);
    if (result) env->SetFloatArrayRegion(result, 0, 12, output);
    return result;
}

extern "C" JNIEXPORT jbyteArray JNICALL
Java_com_dotzuki_player_NativeBridge_panel(JNIEnv *env, jobject, jint after) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (!runner) return nullptr;
    const auto size = dotzuki_mobile_copy_panel(runner, after, nullptr, 0);
    if (!size) return nullptr;
    std::vector<uint8_t> bytes(size);
    dotzuki_mobile_copy_panel(runner, after, bytes.data(), size);
    return bytes_to_array(env, bytes.data(), size);
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_panelAction(JNIEnv *, jobject, jint revision, jint action) {
    std::lock_guard<std::mutex> lock(game_mutex);
    return runner && dotzuki_mobile_panel_action(runner, revision, action);
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_dotzuki_player_NativeBridge_hostEvent(JNIEnv *env, jobject, jbyteArray json) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (!runner || !json) return false;
    const auto length = env->GetArrayLength(json);
    if (length <= 0 || length > 65536) return false;
    std::vector<uint8_t> bytes(length);
    env->GetByteArrayRegion(json, 0, length, reinterpret_cast<jbyte *>(bytes.data()));
    return dotzuki_mobile_host_event(runner, bytes.data(), bytes.size());
}

extern "C" JNIEXPORT jbyteArray JNICALL
Java_com_dotzuki_player_NativeBridge_hostData(JNIEnv *env, jobject, jint channel, jint after) {
    std::lock_guard<std::mutex> lock(game_mutex);
    if (!runner) return nullptr;
    const auto size = dotzuki_mobile_copy_host(runner, channel, after, nullptr, 0);
    if (!size || size > 64 * 1024 * 1024) return nullptr;
    std::vector<uint8_t> bytes(size);
    if (dotzuki_mobile_copy_host(runner, channel, after, bytes.data(), size) != size) return nullptr;
    return bytes_to_array(env, bytes.data(), size);
}
