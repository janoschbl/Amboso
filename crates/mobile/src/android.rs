//! The functions `Native.kt` declares.

use std::sync::OnceLock;

use amboso_core::api::{self, Tokens};
use amboso_core::i18n;
use anyhow::{Context as _, Result};
use jni::objects::{GlobalRef, JClass, JString, JValue};
use jni::sys::{jboolean, jbyteArray, jstring};
use jni::{JNIEnv, JavaVM};

static APP: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

fn read(env: &mut JNIEnv, text: &JString) -> String {
    env.get_string(text).map(Into::into).unwrap_or_default()
}

/// Hands a renewed login to the app, which encrypts it with a key of the phone.
fn keep(key: &str, _round: u64, tokens: &Tokens) -> Result<()> {
    let (vm, class) = APP.get().context("not started")?;
    let mut env = vm.attach_current_thread()?;
    let (key, tokens) = (env.new_string(key)?, env.new_string(serde_json::to_string(tokens)?)?);
    let class: &JClass = class.as_obj().into();
    let result = env.call_static_method(
        class,
        "keep",
        "(Ljava/lang/String;Ljava/lang/String;)V",
        &[JValue::Object(&key), JValue::Object(&tokens)],
    );
    // An exception that is left behind would end the app at the next call.
    if env.exception_check()? {
        env.exception_clear()?;
    }
    result?;
    Ok(())
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_janoschbl_amboso_Native_start(
    mut env: JNIEnv,
    class: JClass,
    folder: JString,
    german: jboolean,
) {
    i18n::speak_german(german != 0);
    crate::keep_in(read(&mut env, &folder).as_ref());
    // Native threads find no classes of the app by name, so it is kept from here.
    if let (Ok(vm), Ok(class)) = (env.get_java_vm(), env.new_global_ref(class)) {
        let _ = APP.set((vm, class));
    }
    api::keep_tokens_with(keep);
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_janoschbl_amboso_Native_call(
    mut env: JNIEnv,
    _: JClass,
    name: JString,
    args: JString,
) -> jstring {
    let (name, args) = (read(&mut env, &name), read(&mut env, &args));
    let answer = crate::call(&name, &args);
    env.new_string(answer).map_or(std::ptr::null_mut(), JString::into_raw)
}

#[unsafe(no_mangle)]
extern "system" fn Java_io_github_janoschbl_amboso_Native_picture(
    mut env: JNIEnv,
    _: JClass,
    url: JString,
) -> jbyteArray {
    let url = read(&mut env, &url);
    crate::picture(&url)
        .and_then(|bytes| env.byte_array_from_slice(&bytes).ok())
        .map_or(std::ptr::null_mut(), |array| array.into_raw())
}
