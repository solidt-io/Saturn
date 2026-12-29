//! The Android entry points accept events only from our in-process
//! activity. Deep links and network messages use separate parsers.
#[cfg(target_os = "android")]
mod android {
    use jni::{
        JNIEnv, JavaVM,
        objects::{GlobalRef, JClass, JString, JValue},
    };
    use rune_ui::Waker;
    use std::sync::{Mutex, OnceLock, mpsc};

    static HOST: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
    static MAILBOX: Mutex<Option<(Waker, mpsc::SyncSender<String>)>> = Mutex::new(None);

    pub fn listen(wake: Waker) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::sync_channel(32);
        if let Ok(mut mailbox) = MAILBOX.lock() {
            *mailbox = Some((wake, tx));
        }
        rx
    }

    // SAFETY: the two exported symbols are unique to SaturnActivity. Their
    // names and signatures match its private static native declarations.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_saturn_mobile_SaturnActivity_bind(env: JNIEnv, class: JClass) {
        if let (Ok(vm), Ok(reference)) = (env.get_java_vm(), env.new_global_ref(class)) {
            let _ = HOST.set((vm, reference));
        }
    }

    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_saturn_mobile_SaturnActivity_incoming(
        mut env: JNIEnv,
        _class: JClass,
        payload: JString,
    ) {
        let Ok(payload) = env.get_string(&payload) else {
            return;
        };
        let value: String = payload.into();
        if value.len() > 2_570_000 {
            return;
        }
        let Some((wake, tx)) = MAILBOX.lock().ok().and_then(|mailbox| mailbox.clone()) else {
            return;
        };
        if tx.try_send(value).is_ok() {
            wake();
        }
    }

    pub fn post(payload: serde_json::Value) -> bool {
        let Some((vm, class)) = HOST.get() else {
            return false;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return false;
        };
        let result = env.with_local_frame(4, |env| -> jni::errors::Result<bool> {
            let text = env.new_string(payload.to_string())?;
            env.call_static_method(
                class,
                "command",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&text)],
            )?
            .z()
        });
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result.unwrap_or(false)
    }
}

#[cfg(target_os = "android")]
pub use android::{listen, post};

#[cfg(target_os = "ios")]
mod apple {
    use rune_ui::Waker;
    use std::sync::{Mutex, mpsc};

    static MAILBOX: Mutex<Option<(Waker, mpsc::SyncSender<String>)>> = Mutex::new(None);

    pub fn listen(wake: Waker) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::sync_channel(8);
        if let Ok(mut mailbox) = MAILBOX.lock() {
            *mailbox = Some((wake, tx));
        }
        rx
    }

    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn saturn_capture_command(bytes: *const u8, len: usize);
    }

    // SAFETY: Capture.m synchronously passes the immutable bytes and length
    // of its live NSData. Only a copied UTF-8 message crosses the queue.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn saturn_mobile_event(data: *const u8, count: usize) {
        if data.is_null() || count > 2_570_000 {
            return;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data, count) };
        let Ok(payload) = std::str::from_utf8(bytes) else {
            return;
        };
        if let Some((wake, tx)) = MAILBOX.lock().ok().and_then(|v| v.clone())
            && tx.try_send(payload.into()).is_ok()
        {
            wake();
        }
    }

    #[allow(unsafe_code)]
    pub fn post(request: serde_json::Value) -> bool {
        if !matches!(
            request["kind"].as_str(),
            Some("scan" | "beginRecording" | "cancelCapture" | "endRecording" | "voiceLanguages")
        ) {
            return false;
        }
        let encoded = request.to_string();
        // SAFETY: The native bridge copies this UTF-8 buffer synchronously
        // before scheduling work on the iOS main queue.
        unsafe {
            saturn_capture_command(encoded.as_ptr(), encoded.len());
        }
        true
    }
}
#[cfg(target_os = "ios")]
pub use apple::{listen, post};

#[cfg(not(any(target_os = "android", target_os = "ios", test)))]
pub fn post(_: serde_json::Value) -> bool {
    false
}

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
mod test {
    use serde_json::Value;
    use std::cell::RefCell;
    thread_local! {static MESSAGES:RefCell<Option<Vec<Value>>>=const{RefCell::new(None)};}
    pub fn recording() -> Vec<Value> {
        MESSAGES.with(|cell| cell.replace(Some(vec![])).unwrap_or_default())
    }
    pub fn post(request: Value) -> bool {
        MESSAGES.with(|cell| {
            if let Some(log) = cell.borrow_mut().as_mut() {
                log.push(request);
                true
            } else {
                false
            }
        })
    }
}
#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
pub use test::{post, recording};
