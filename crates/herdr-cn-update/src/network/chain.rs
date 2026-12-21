//! Check the peer of the *actual* WinHTTP request before using its headers
//! or body. A different connection's successful handshake proves nothing
//! about this one. Keep the full-chain revocation requirement of Schannel.
use std::{ffi::c_void, ptr, time::Instant};
use windows_sys::Win32::{
    Foundation::{CERT_E_CN_NO_MATCH, CERT_E_REVOKED, GetLastError},
    Networking::WinHttp::{WINHTTP_OPTION_SERVER_CERT_CONTEXT, WinHttpQueryOption},
    Security::Cryptography::*,
};

struct Peer(*const CERT_CONTEXT);
impl Drop for Peer {
    fn drop(&mut self) {
        // SAFETY: WinHttpQueryOption returned one duplicated reference.
        unsafe { CertFreeCertificateContext(self.0) };
    }
}

struct Chain(*mut CERT_CHAIN_CONTEXT);
impl Drop for Chain {
    fn drop(&mut self) {
        // SAFETY: CertGetCertificateChain returned one owned context.
        unsafe { CertFreeCertificateChain(self.0) };
    }
}

fn api(ok: i32, operation: &str) -> Result<(), String> {
    if ok == 0 {
        // SAFETY: read the calling thread's error immediately after failure.
        let code = unsafe { GetLastError() };
        return Err(format!("证书校验失败 / {operation} (0x{code:08X})"));
    }
    Ok(())
}

// Success from CertVerifyCertificateChainPolicy only means it ran. Require
// both the chain builder and SSL policy to report zero outstanding errors.
fn verdict(trust: u32, status: &CERT_CHAIN_POLICY_STATUS) -> Result<(), String> {
    let error = status.dwError;
    if trust == 0 && error == 0 {
        return Ok(());
    }
    let reason = if trust & CERT_TRUST_IS_REVOKED != 0 || error == CERT_E_REVOKED as u32 {
        "证书已吊销 / Certificate revoked"
    } else if error == CERT_E_CN_NO_MATCH as u32 {
        "证书主机名不匹配 / Hostname mismatch"
    } else if trust & CERT_TRUST_IS_OFFLINE_REVOCATION != 0 {
        "吊销服务离线 / Revocation offline"
    } else if trust & CERT_TRUST_REVOCATION_STATUS_UNKNOWN != 0 {
        "无法确认吊销状态 / Revocation status unknown"
    } else {
        "证书链校验失败 / Certificate chain rejected"
    };
    let location = match (status.lChainIndex, status.lElementIndex) {
        (c, e) if c >= 0 && e >= 0 => format!("chain[{c}][{e}], "),
        (c, _) if c >= 0 => format!("chain[{c}], "),
        _ => String::new(),
    };
    Err(format!(
        "{reason} ({location}trust 0x{trust:08X}, policy 0x{error:08X})"
    ))
}

pub(super) fn verify(request: *mut c_void, host: &str, timeout_ms: u32) -> Result<(), String> {
    if request.is_null() || host.is_empty() || host.contains('\0') || timeout_ms == 0 {
        return Err("证书校验参数无效 / Invalid certificate check parameters".into());
    }
    let start = Instant::now();
    let mut cert = ptr::null::<CERT_CONTEXT>();
    let mut size = size_of_val(&cert) as u32;
    // SAFETY: the caller retains the synchronous HTTPS request while we
    // query it. The output is a pointer-sized certificate reference.
    unsafe {
        api(
            WinHttpQueryOption(
                request,
                WINHTTP_OPTION_SERVER_CERT_CONTEXT,
                ptr::from_mut(&mut cert).cast(),
                &mut size,
            ),
            "WinHttpQueryOption",
        )?;
    }
    if cert.is_null() {
        return Err("未取得服务器证书 / Missing peer certificate".into());
    }
    let peer = Peer(cert);
    let mut oid = szOID_PKIX_KP_SERVER_AUTH.cast_mut();
    let params = CERT_CHAIN_PARA {
        cbSize: size_of::<CERT_CHAIN_PARA>() as u32,
        RequestedUsage: CERT_USAGE_MATCH {
            dwType: USAGE_MATCH_TYPE_AND,
            Usage: CTL_USAGE {
                cUsageIdentifier: 1,
                rgpszUsageIdentifier: &mut oid,
            },
        },
        dwUrlRetrievalTimeout: timeout_ms,
        ..Default::default()
    };
    let mut context = ptr::null_mut();
    // SAFETY: the peer owns its additional store. All inputs, including
    // the server-auth OID, live through this synchronous CryptoAPI call.
    unsafe {
        api(
            CertGetCertificateChain(
                ptr::null_mut(),
                peer.0,
                ptr::null(),
                (*peer.0).hCertStore,
                &params,
                CERT_CHAIN_REVOCATION_CHECK_CHAIN | CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT,
                ptr::null(),
                &mut context,
            ),
            "CertGetCertificateChain",
        )?;
    }
    if context.is_null() {
        return Err("未取得证书链 / Missing certificate chain".into());
    }
    let chain = Chain(context);
    let mut name: Vec<_> = host.encode_utf16().chain([0]).collect();
    let mut ssl = HTTPSPolicyCallbackData {
        Anonymous: HTTPSPolicyCallbackData_0 {
            cbStruct: size_of::<HTTPSPolicyCallbackData>() as u32,
        },
        dwAuthType: AUTHTYPE_SERVER,
        fdwChecks: 0,
        pwszServerName: name.as_mut_ptr(),
    };
    let policy = CERT_CHAIN_POLICY_PARA {
        cbSize: size_of::<CERT_CHAIN_POLICY_PARA>() as u32,
        dwFlags: 0,
        pvExtraPolicyPara: ptr::from_mut(&mut ssl).cast(),
    };
    let mut status = CERT_CHAIN_POLICY_STATUS {
        cbSize: size_of::<CERT_CHAIN_POLICY_STATUS>() as u32,
        lChainIndex: -1,
        lElementIndex: -1,
        ..Default::default()
    };
    // SAFETY: the chain, policy, and NUL-terminated server name remain
    // alive through policy evaluation. No subject or URL is disclosed.
    unsafe {
        api(
            CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain.0, &policy, &mut status),
            "CertVerifyCertificateChainPolicy",
        )?;
        verdict((*chain.0).TrustStatus.dwErrorStatus, &status)?;
    }
    if start.elapsed().as_millis() >= u128::from(timeout_ms) {
        return Err("证书校验超时 / Certificate check timed out".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::CRYPT_E_NO_REVOCATION_CHECK;

    #[test]
    fn policy_success_cannot_override_chain_errors() {
        let policy = CERT_CHAIN_POLICY_STATUS::default();
        assert!(verdict(0, &policy).is_ok());
        for trust in [
            CERT_TRUST_REVOCATION_STATUS_UNKNOWN,
            CERT_TRUST_IS_OFFLINE_REVOCATION,
            CERT_TRUST_IS_REVOKED,
            CERT_TRUST_IS_NOT_TIME_VALID,
            CERT_TRUST_IS_NOT_VALID_FOR_USAGE,
            CERT_TRUST_IS_PARTIAL_CHAIN,
            CERT_TRUST_IS_UNTRUSTED_ROOT,
            u32::MAX,
        ] {
            assert!(verdict(trust, &policy).is_err());
        }
    }

    #[test]
    fn policy_failures_and_unknown_revocation_are_localized_without_peer_data() {
        let mut status = CERT_CHAIN_POLICY_STATUS {
            dwError: CERT_E_CN_NO_MATCH as u32,
            ..Default::default()
        };
        assert!(
            verdict(0, &status)
                .unwrap_err()
                .contains("Hostname mismatch")
        );
        status.dwError = CRYPT_E_NO_REVOCATION_CHECK as u32;
        status.lElementIndex = 1;
        let message = verdict(CERT_TRUST_REVOCATION_STATUS_UNKNOWN, &status).unwrap_err();
        assert!(message.contains("chain[0][1]") && message.contains("0x80092012"));
        assert!(verdict(0, &status).is_err());
    }
}
