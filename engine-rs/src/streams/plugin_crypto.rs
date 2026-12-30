//! Port of PluginCrypto.desktop.kt. RSA and ECDSA sign/verify need crates the workspace does not
//! have, so `plugin_sign` / `plugin_verify` report that instead of answering.
use aes::cipher::{generic_array::GenericArray, BlockDecrypt, BlockEncrypt, KeyInit};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Digest;

fn token(algorithm: &str) -> String { algorithm.to_uppercase().replace(['-', '_', '/', ' '], "") }

pub fn plugin_get_random_values(len: usize) -> Vec<u8> {
    // Bounded so a plugin cannot ask for gigabytes.
    let mut bytes = vec![0u8; len.min(16 * 1024 * 1024)];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn plugin_digest(algorithm: &str, data: &[u8]) -> anyhow::Result<Vec<u8>> {
    Ok(match token(algorithm).as_str() {
        "MD5" => md5::Md5::digest(data).to_vec(),
        "SHA1" => sha1::Sha1::digest(data).to_vec(),
        "SHA256" => sha2::Sha256::digest(data).to_vec(),
        "SHA384" => sha2::Sha384::digest(data).to_vec(),
        "SHA512" => sha2::Sha512::digest(data).to_vec(),
        _ => anyhow::bail!("Unsupported digest algorithm: {algorithm}"),
    })
}

pub fn plugin_digest_hex(algorithm: &str, data: &str) -> anyhow::Result<String> {
    Ok(hex::encode(plugin_digest(algorithm, data.as_bytes())?))
}

pub fn plugin_hmac(algorithm: &str, key: &[u8], data: &[u8]) -> anyhow::Result<Vec<u8>> {
    macro_rules! run {
        ($hash:ty) => {{
            let mut mac = <Hmac<$hash> as Mac>::new_from_slice(key).map_err(|_| anyhow::anyhow!("Invalid HMAC key"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }};
    }
    let name = token(algorithm);
    // Java's SecretKeySpec refuses an empty key.
    anyhow::ensure!(!key.is_empty(), "Empty key");
    Ok(match name.strip_prefix("HMAC").unwrap_or(&name) {
        "MD5" => run!(md5::Md5),
        "SHA1" => run!(sha1::Sha1),
        "SHA256" => run!(sha2::Sha256),
        "SHA384" => run!(sha2::Sha384),
        "SHA512" => run!(sha2::Sha512),
        _ => anyhow::bail!("Unsupported HMAC algorithm: {algorithm}"),
    })
}

pub fn plugin_hmac_hex(algorithm: &str, key: &str, data: &str) -> anyhow::Result<String> {
    Ok(hex::encode(plugin_hmac(algorithm, key.as_bytes(), data.as_bytes())?))
}

pub fn plugin_pbkdf2(password: &[u8], salt: &[u8], iterations: i64, key_size_bits: i64, algorithm: &str) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(iterations > 0, "PBKDF2 iterations must be positive");
    anyhow::ensure!(
        key_size_bits > 0 && key_size_bits % 8 == 0 && key_size_bits <= 1 << 20 && iterations <= 10_000_000,
        "PBKDF2 key size must be a positive byte-aligned bit length"
    );
    let length = (key_size_bits / 8) as usize;
    let mut out = Vec::with_capacity(length);
    let mut block = 1u32;
    while out.len() < length {
        let mut first = salt.to_vec();
        first.extend_from_slice(&block.to_be_bytes());
        let mut u = plugin_hmac(algorithm, password, &first)?;
        let mut t = u.clone();
        for _ in 1..iterations {
            u = plugin_hmac(algorithm, password, &u)?;
            t.iter_mut().zip(&u).for_each(|(a, b)| *a ^= b);
        }
        let take = t.len().min(length - out.len());
        out.extend_from_slice(&t[..take]);
        block += 1;
    }
    Ok(out)
}

enum Aes { A128(aes::Aes128), A192(aes::Aes192), A256(aes::Aes256) }

impl Aes {
    fn new(key: &[u8]) -> anyhow::Result<Self> {
        let bad = || anyhow::anyhow!("AES key must be 16, 24, or 32 bytes");
        Ok(match key.len() {
            16 => Self::A128(aes::Aes128::new_from_slice(key).map_err(|_| bad())?),
            24 => Self::A192(aes::Aes192::new_from_slice(key).map_err(|_| bad())?),
            32 => Self::A256(aes::Aes256::new_from_slice(key).map_err(|_| bad())?),
            _ => return Err(bad()),
        })
    }
    fn encrypt(&self, block: &mut [u8; 16]) {
        let b = GenericArray::from_mut_slice(block);
        match self { Self::A128(c) => c.encrypt_block(b), Self::A192(c) => c.encrypt_block(b), Self::A256(c) => c.encrypt_block(b) }
    }
    fn decrypt(&self, block: &mut [u8; 16]) {
        let b = GenericArray::from_mut_slice(block);
        match self { Self::A128(c) => c.decrypt_block(b), Self::A192(c) => c.decrypt_block(b), Self::A256(c) => c.decrypt_block(b) }
    }
}

fn block_of(bytes: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..bytes.len().min(16)].copy_from_slice(&bytes[..bytes.len().min(16)]);
    out
}

/// GF(2^128) multiplication as GCM defines it.
fn gf_mul(x: u128, y: u128) -> u128 {
    let (mut z, mut v) = (0u128, y);
    for i in 0..128 {
        if x & (1u128 << (127 - i)) != 0 { z ^= v; }
        let carry = v & 1;
        v >>= 1;
        if carry != 0 { v ^= 0xe1u128 << 120; }
    }
    z
}

fn ghash(h: u128, parts: &[&[u8]], lengths: u128) -> u128 {
    let mut y = 0u128;
    for part in parts {
        for chunk in part.chunks(16) {
            y = gf_mul(y ^ u128::from_be_bytes(block_of(chunk)), h);
        }
    }
    gf_mul(y ^ lengths, h)
}

/// AES-GCM with a 128-bit tag appended to the ciphertext and no additional data.
fn gcm(cipher: &Aes, iv: &[u8], data: &[u8], encrypt: bool) -> anyhow::Result<Vec<u8>> {
    let mut zero = [0u8; 16];
    cipher.encrypt(&mut zero);
    let h = u128::from_be_bytes(zero);
    let j0 = if iv.len() == 12 {
        let mut j = block_of(iv);
        j[15] = 1;
        u128::from_be_bytes(j)
    } else {
        ghash(h, &[iv], (iv.len() as u128) * 8)
    };
    let (input, tag) = if encrypt {
        (data, None)
    } else {
        anyhow::ensure!(data.len() >= 16, "Tag mismatch");
        let (text, tag) = data.split_at(data.len() - 16);
        (text, Some(tag))
    };
    let mut counter = j0;
    let mut out = Vec::with_capacity(input.len() + 16);
    for chunk in input.chunks(16) {
        counter = (counter & !0xffff_ffffu128) | u128::from((counter as u32).wrapping_add(1));
        let mut stream = counter.to_be_bytes();
        cipher.encrypt(&mut stream);
        out.extend(chunk.iter().zip(stream).map(|(a, b)| a ^ b));
    }
    let ciphertext: &[u8] = if encrypt { &out } else { input };
    let s = ghash(h, &[ciphertext], (ciphertext.len() as u128) * 8);
    let mut mask = j0.to_be_bytes();
    cipher.encrypt(&mut mask);
    let expected = (s ^ u128::from_be_bytes(mask)).to_be_bytes();
    match tag {
        None => out.extend_from_slice(&expected),
        Some(tag) => anyhow::ensure!(tag == expected, "Tag mismatch"),
    }
    Ok(out)
}

fn plugin_aes(encrypt: bool, mode: &str, key: &[u8], iv: &[u8], data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let name = token(mode);
    let padded = !name.contains("NOPADDING");
    let is_gcm = name.contains("GCM");
    let is_ecb = !is_gcm && name.contains("ECB");
    let cipher = Aes::new(key)?;
    if !is_ecb { anyhow::ensure!(!iv.is_empty(), "AES mode {mode} requires an IV"); }
    if is_gcm { return gcm(&cipher, iv, data, encrypt); }
    if !is_ecb { anyhow::ensure!(iv.len() == 16, "Wrong IV length: must be 16 bytes long"); }
    let mut previous = block_of(iv);
    let mut input = data.to_vec();
    if encrypt && padded {
        let pad = 16 - input.len() % 16;
        input.extend(std::iter::repeat(pad as u8).take(pad));
    }
    anyhow::ensure!(input.len() % 16 == 0, "Input length not multiple of 16 bytes");
    let mut out = Vec::with_capacity(input.len());
    for chunk in input.chunks(16) {
        let mut block = block_of(chunk);
        if encrypt {
            if !is_ecb { block.iter_mut().zip(previous).for_each(|(a, b)| *a ^= b); }
            cipher.encrypt(&mut block);
            previous = block;
        } else {
            let original = block;
            cipher.decrypt(&mut block);
            if !is_ecb { block.iter_mut().zip(previous).for_each(|(a, b)| *a ^= b); }
            previous = original;
        }
        out.extend_from_slice(&block);
    }
    if !encrypt && padded && !out.is_empty() {
        let pad = usize::from(out[out.len() - 1]);
        anyhow::ensure!(
            (1..=16).contains(&pad) && out[out.len() - pad..].iter().all(|b| usize::from(*b) == pad),
            "Bad padding"
        );
        out.truncate(out.len() - pad);
    }
    Ok(out)
}

pub fn plugin_aes_encrypt(mode: &str, key: &[u8], iv: &[u8], data: &[u8]) -> anyhow::Result<Vec<u8>> { plugin_aes(true, mode, key, iv, data) }
pub fn plugin_aes_decrypt(mode: &str, key: &[u8], iv: &[u8], data: &[u8]) -> anyhow::Result<Vec<u8>> { plugin_aes(false, mode, key, iv, data) }

pub fn plugin_sign(algorithm: &str, _key: &[u8], _data: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::bail!("Signature algorithm not available: {algorithm}")
}
pub fn plugin_verify(algorithm: &str, _key: &[u8], _signature: &[u8], _data: &[u8]) -> anyhow::Result<bool> {
    anyhow::bail!("Signature algorithm not available: {algorithm}")
}

pub fn plugin_base64_encode(data: &str) -> String { base64::engine::general_purpose::STANDARD.encode(data.as_bytes()) }

pub fn plugin_base64_decode(data: &str) -> anyhow::Result<String> {
    let mut text = data.trim().replace(['\n', '\r', ' '], "").replace('-', "+").replace('_', "/");
    let pad = (4 - text.len() % 4) % 4;
    text.push_str(&"=".repeat(pad));
    Ok(String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(text)?).into_owned())
}

pub fn plugin_utf8_to_hex(value: &str) -> String { hex::encode(value.as_bytes()) }

pub fn plugin_hex_to_byte_array(text: &str) -> anyhow::Result<Vec<u8>> {
    let lower = text.trim().to_lowercase().replace(' ', "");
    let normalized = lower.strip_prefix("0x").unwrap_or(&lower);
    if normalized.is_empty() { return Ok(Vec::new()); }
    let even = if normalized.len() % 2 == 0 { normalized.to_string() } else { format!("0{normalized}") };
    Ok(hex::decode(even)?)
}

pub fn plugin_hex_to_utf8(text: &str) -> anyhow::Result<String> {
    Ok(String::from_utf8_lossy(&plugin_hex_to_byte_array(text)?).into_owned())
}
