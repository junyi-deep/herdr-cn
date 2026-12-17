//! The JSON config contains only an opaque account id. A changed endpoint or
//! username invalidates the saved account, even if the JSON is edited by hand.

#[cfg(target_os = "macos")]
mod platform {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    const SERVICE: &str = "io.github.junyi-deep.herdr-cn.update";
    pub fn store(key: &str, bytes: &[u8]) -> bool {
        set_generic_password(SERVICE, key, bytes).is_ok()
    }
    pub fn read(key: &str) -> Option<Vec<u8>> {
        get_generic_password(SERVICE, key).ok()
    }
    pub fn forget(key: &str) -> bool {
        delete_generic_password(SERVICE, key).is_ok()
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Security::Credentials::*;
    fn target(key: &str) -> Vec<u16> {
        format!("herdr-cn/update/{key}\0").encode_utf16().collect()
    }
    pub fn store(key: &str, bytes: &[u8]) -> bool {
        let mut name = target(key);
        let mut user = target("proxy");
        let mut blob = bytes.to_owned();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlob: blob.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            UserName: user.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: pointers refer to live buffers for this synchronous Win32 call.
        unsafe { CredWriteW(&cred, 0) != 0 }
    }
    pub fn read(key: &str) -> Option<Vec<u8>> {
        let mut p = std::ptr::null_mut();
        // SAFETY: CredReadW returns an owned credential on success. Copy its
        // sized blob before releasing the complete allocation exactly once.
        unsafe {
            if CredReadW(target(key).as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 {
                return None;
            }
            let value = if (*p).CredentialBlobSize == 0 || (*p).CredentialBlob.is_null() {
                None
            } else {
                Some(
                    std::slice::from_raw_parts(
                        (*p).CredentialBlob,
                        (*p).CredentialBlobSize as usize,
                    )
                    .to_vec(),
                )
            };
            CredFree(p.cast());
            value
        }
    }
    pub fn forget(key: &str) -> bool {
        // SAFETY: temporary NUL-terminated name lives for this call.
        unsafe { CredDeleteW(target(key).as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    pub fn store(_: &str, _: &[u8]) -> bool {
        false
    }
    pub fn forget(_: &str) -> bool {
        false
    }
    pub fn read(_: &str) -> Option<Vec<u8>> {
        None
    }
}

pub use platform::{forget, read, store};
