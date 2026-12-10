use crate::{
    api::{self, Api, Error},
    dispatch, LOGINS,
};
use serde_json::{json, Value};
use std::{
    ffi::{c_char, c_void, CStr},
    panic::catch_unwind,
    ptr, slice,
};

#[repr(C)]
pub struct Buffer {
    ptr: *mut u8,
    len: usize,
}

type HostCall =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize, *mut Buffer) -> i32;
type Free = unsafe extern "C" fn(*mut c_void, usize);

#[repr(C)]
pub struct HostApi {
    version: u32,
    context: *mut c_void,
    call: Option<HostCall>,
    free: Option<Free>,
}

#[repr(C)]
pub struct PluginApi {
    version: u32,
    call: unsafe extern "C" fn(*const c_char, *const u8, usize, *mut Buffer) -> i32,
    free: Free,
    shutdown: extern "C" fn(),
}

#[no_mangle]
pub unsafe extern "C" fn cliproxy_plugin_init(host: *const HostApi, plugin: *mut PluginApi) -> i32 {
    let Some(host) = host.as_ref() else { return 1 };
    if plugin.is_null() || host.version != 1 {
        return 1;
    }
    plugin.write(PluginApi {
        version: 1,
        call: plugin_call,
        free: plugin_free,
        shutdown,
    });
    0
}

extern "C" fn shutdown() {
    LOGINS.clear();
}

unsafe extern "C" fn plugin_free(ptr: *mut c_void, len: usize) {
    if !ptr.is_null() {
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(
            ptr.cast::<u8>(),
            len,
        )));
    }
}

unsafe extern "C" fn plugin_call(
    method: *const c_char,
    request: *const u8,
    len: usize,
    output: *mut Buffer,
) -> i32 {
    if output.is_null() {
        return 1;
    }
    output.write(Buffer {
        ptr: ptr::null_mut(),
        len: 0,
    });
    if method.is_null() || (len > 0 && request.is_null()) || len > isize::MAX as usize {
        return 1;
    }
    let result = catch_unwind(|| {
        let method = CStr::from_ptr(method)
            .to_str()
            .map_err(|_| Error::new("Invalid CPA method"))?;
        let request = if len == 0 {
            Value::Null
        } else {
            serde_json::from_slice(slice::from_raw_parts(request, len))
                .map_err(|_| Error::new("Invalid CPA request"))?
        };
        let send = |url: &str, payload: api::Payload<'_>| api::send(&request, url, payload);
        dispatch(method, &request, &Api { send: &send })
    })
    .unwrap_or_else(|_| Err(Error::new("Qwen Code plugin failed")));
    let envelope = match result {
        Ok(value) => json!({"ok":true,"result":value}),
        Err(e) => {
            json!({"ok":false,"error":{"code":"qwen_oauth_error","message":e.message,"http_status":e.status}})
        }
    };
    let bytes = envelope.to_string().into_bytes().into_boxed_slice();
    let len = bytes.len();
    output.write(Buffer {
        ptr: Box::into_raw(bytes) as *mut u8,
        len,
    });
    0
}
