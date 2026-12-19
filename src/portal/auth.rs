//! Encodes the SRBX1 login payload and computes its authentication fields.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use md5::Md5;
use sha1::{Digest, Sha1};

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(4)
        .map(|b| {
            let mut n = [0; 4];
            n[..b.len()].copy_from_slice(b);
            u32::from_le_bytes(n)
        })
        .collect()
}

// SRBX1 uses wrapping 32-bit little-endian arithmetic and a nonstandard alphabet.
fn encode(info: &str, secret: &str) -> String {
    let mut v = words(info.as_bytes());
    let length = info.len() as u32;
    v.push(length);
    let mut key = words(secret.as_bytes());
    key.resize(4, 0);
    let mut sum = 0u32;
    let mut prev = length;
    for _ in 0..6 + 52 / v.len() {
        sum = sum.wrapping_add(0x9e3779b9);
        for i in 0..v.len() {
            let next = v[(i + 1) % v.len()];
            let a = (prev >> 5) ^ (next << 2);
            let b = ((next >> 3) ^ (prev << 4)) ^ (sum ^ next);
            let c = key[(i & 3) ^ ((sum as usize >> 2) & 3)] ^ prev;
            v[i] = v[i].wrapping_add(a).wrapping_add(b).wrapping_add(c);
            prev = v[i];
        }
    }
    let data: Vec<_> = v.into_iter().flat_map(u32::to_le_bytes).collect();
    let alphabet = base64::alphabet::Alphabet::new(
        "LVoJPiCN2R8G90yg+hmFHuacZ1OWMnrsSTXkYpUq/3dlbfKwv6xztjI7DeBE45QA",
    )
    .expect("the SRBX1 alphabet has 64 distinct symbols");
    let engine = base64::engine::GeneralPurpose::new(&alphabet, STANDARD.config().to_owned());
    format!("{{SRBX1}}{}", engine.encode(data))
}

pub(super) struct LoginFields {
    pub(super) info: String,
    pub(super) digest: String,
    pub(super) checksum: String,
}

pub(super) fn login_fields(
    user: &str,
    password: &str,
    ip: &str,
    ac: &str,
    secret: &str,
) -> LoginFields {
    // Preserve JavaScriptSerializer's field order and escaping before computing the checksum.
    #[derive(serde::Serialize)]
    struct Info<'a> {
        username: &'a str,
        password: &'a str,
        ip: &'a str,
        acid: &'a str,
        enc_ver: &'a str,
    }
    let json = serde_json::to_string(&Info {
        username: user,
        password,
        ip,
        acid: ac,
        enc_ver: "srun_bx1",
    })
    .expect("the login payload contains only string fields")
    .replace('&', "\\u0026")
    .replace('<', "\\u003c")
    .replace('>', "\\u003e")
    .replace('\'', "\\u0027")
    .replace('\u{85}', "\\u0085")
    .replace('\u{2028}', "\\u2028")
    .replace('\u{2029}', "\\u2029");
    let info = encode(&json, secret);
    let mut mac =
        Hmac::<Md5>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(password.as_bytes());
    let digest = format!("{:x}", mac.finalize().into_bytes());
    let payload = ["", user, &digest, ac, ip, "200", "1", &info].join(secret);
    LoginFields {
        info,
        digest,
        checksum: format!("{:x}", Sha1::digest(payload.as_bytes())),
    }
}
