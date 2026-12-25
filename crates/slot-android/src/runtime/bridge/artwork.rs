//! Focused shelf cart fanart requests (runtime/fanart.rs, FocusedArtwork.kt).
use super::*;

/// The focused cart's next fanart request: {token, platform, stem, rommId}.
#[unsafe(no_mangle)]
pub extern "system" fn Java_fyi_slot_konkr_MainActivity_nativePollFocusedArtwork(
    env: JNIEnv<'_>, _this: JObject<'_>,
) -> jstring {
    let request = fanart::FOCUSED_ARTWORK_REQUEST.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
    request.and_then(|s| env.new_string(s).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

/// The focused cart's fanart: the cached PNG path, or "" when there is none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_fyi_slot_konkr_MainActivity_nativeFocusedArtwork(
    mut env: JNIEnv<'_>, _this: JObject<'_>, token: jni::sys::jlong, path: JString<'_>,
) {
    let Ok(path) = env.get_string(&path).map(|s| s.to_string_lossy().into_owned()) else { return };
    push(Input::FocusedArtwork { token: token.max(0) as u64, path });
}
