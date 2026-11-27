//! Signed `.rfb` archives: an app embeds a public key and loads only
//! bundles signed with the matching secret key.
//!
//! A signed archive is the plain archive followed by a 72 byte trailer:
//! the Ed25519 signature (64 bytes) of everything before it, then the 8
//! bytes `RFBSIG1\0`. A reader that does not check signatures skips the
//! trailer, so one file works for both.

use crate::ed25519;

/// The last 8 bytes of a signed archive.
pub const SIGNATURE_MAGIC: &[u8; 8] = b"RFBSIG1\0";
/// Size of the trailer of a signed archive.
pub const TRAILER_LEN: usize = 72;

/// A public key: 32 bytes.
pub type PublicKey = [u8; 32];
/// A secret key (the Ed25519 seed): 32 bytes. Keep it out of the app.
pub type SecretKey = [u8; 32];

/// Split a file into the archive and its signature, when it has one.
pub fn split_signature(bytes: &[u8]) -> (&[u8], Option<&[u8; 64]>) {
    match bytes.len().checked_sub(TRAILER_LEN) {
        Some(n) if bytes.ends_with(SIGNATURE_MAGIC) => (&bytes[..n], bytes[n..n + 64].try_into().ok()),
        _ => (bytes, None),
    }
}

/// The public key of a secret key.
pub fn public_key(secret: &SecretKey) -> PublicKey {
    ed25519::public_key(secret)
}

/// Sign an archive: returns it with the trailer. An old trailer is replaced.
pub fn sign_rfb(bytes: &[u8], secret: &SecretKey) -> Vec<u8> {
    let (archive, _) = split_signature(bytes);
    let mut out = Vec::with_capacity(archive.len() + TRAILER_LEN);
    out.extend_from_slice(archive);
    out.extend_from_slice(&ed25519::sign(secret, archive));
    out.extend_from_slice(SIGNATURE_MAGIC);
    out
}

/// Check the signature of a signed archive. Returns the archive without
/// the trailer. An unsigned file, a wrong key and a changed byte all fail.
pub fn verify_rfb<'a>(bytes: &'a [u8], public: &PublicKey) -> Result<&'a [u8], String> {
    let (archive, Some(signature)) = split_signature(bytes) else {
        return Err("the bundle is not signed".into());
    };
    if ed25519::verify(public, archive, signature) { Ok(archive) } else { Err("the bundle's signature does not match the key".into()) }
}

/// 64 hex digits to a key.
pub fn parse_key(hex: &str) -> Result<[u8; 32], String> {
    let hex = hex.trim();
    if hex.len() != 64 || !hex.is_ascii() {
        return Err("a key is 64 hex digits".into());
    }
    let mut key = [0u8; 32];
    for (i, k) in key.iter_mut().enumerate() {
        *k = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| "a key is 64 hex digits".to_string())?;
    }
    Ok(key)
}

/// A key as 64 hex digits.
pub fn key_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// A new secret key from the system's random source.
pub fn new_secret_key() -> std::io::Result<SecretKey> {
    let mut key = [0u8; 32];
    os_random(&mut key)?;
    Ok(key)
}

#[cfg(unix)]
fn os_random(out: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(out)
}

#[cfg(windows)]
fn os_random(out: &mut [u8]) -> std::io::Result<()> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    // SAFETY: `out` is a writable buffer of the given length.
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), out.as_mut_ptr(), out.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status >= 0 { Ok(()) } else { Err(std::io::Error::other(format!("BCryptGenRandom failed ({status:#x})"))) }
}

#[cfg(not(any(unix, windows)))]
fn os_random(_: &mut [u8]) -> std::io::Result<()> {
    Err(std::io::Error::other("no random source on this system"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive() -> Vec<u8> {
        crate::write_rfb(&[("a.rfml".to_string(), b"<box/>".to_vec()), ("b.css".to_string(), vec![b'x'; 9000])], true)
    }

    #[test]
    fn sign_and_verify() {
        let secret = [3u8; 32];
        let public = public_key(&secret);
        let plain = archive();
        let signed = sign_rfb(&plain, &secret);
        assert_eq!(signed.len(), plain.len() + TRAILER_LEN);
        assert_eq!(verify_rfb(&signed, &public).unwrap(), &plain[..]);
        // signing again replaces the trailer
        assert_eq!(sign_rfb(&signed, &secret), signed);
        // an unsigned file, another key, a changed byte
        assert!(verify_rfb(&plain, &public).unwrap_err().contains("not signed"));
        assert!(verify_rfb(&signed, &public_key(&[4u8; 32])).is_err());
        for i in [0, 5, plain.len() / 2, plain.len() - 1, plain.len(), plain.len() + 63] {
            let mut bad = signed.clone();
            bad[i] ^= 0x40;
            assert!(verify_rfb(&bad, &public).is_err(), "changed byte {i}");
        }
        // cut short
        assert!(verify_rfb(&signed[..signed.len() - 1], &public).is_err());
        assert!(verify_rfb(&[], &public).is_err());
    }

    #[test]
    fn readers_take_signed_archives() {
        let signed = sign_rfb(&archive(), &[3u8; 32]);
        let b = crate::Bundle::from_rfb(signed.clone()).unwrap();
        assert_eq!(b.get("a.rfml").as_deref(), Some(&b"<box/>"[..]));
        assert_eq!(crate::read_rfb(&signed).unwrap().len(), 2);
        let v = crate::Bundle::from_signed_rfb(signed.clone(), &public_key(&[3u8; 32])).unwrap();
        assert_eq!(v.len(), 2);
        assert!(crate::Bundle::from_signed_rfb(signed, &[9u8; 32]).is_err());
        assert!(crate::Bundle::from_signed_rfb(archive(), &public_key(&[3u8; 32])).is_err());
    }

    #[test]
    fn keys_as_hex() {
        let k = new_secret_key().unwrap();
        assert_ne!(k, [0u8; 32]);
        assert_eq!(parse_key(&key_hex(&k)).unwrap(), k);
        assert!(parse_key("12").is_err());
        assert!(parse_key(&"g".repeat(64)).is_err());
    }
}
