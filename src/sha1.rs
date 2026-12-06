//! Hand-rolled SHA-1 (FIPS 180-4).
//!
//! Needed for backup file naming (`sha1(relative_path)[..12] + "__" + basename`).
//! Kept dependency-free so the crate stays at `serde` + `serde_json`.

/// Returns the lowercase hex SHA-1 digest of `data`.
pub fn sha1_hex(data: &[u8]) -> String {
    let digest = sha1(data);
    let mut out = String::with_capacity(40);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];

    // Message padding: 0x80, zeros, then 64-bit big-endian bit length.
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in msg.chunks_exact(64) {
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);

        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn matches_backup_names() {
        // Real relative paths from an installed profile; the 12-char prefix must
        // line up with the backup files this tool writes.
        let cases: [(&str, &str); 6] = [
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-code\5.12.3-wb.45538627.gecf7b820.hab444e380f8a\prompt.tpl",
                "c5c409889601",
            ),
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-code\5.9.3-wb.42398134.gd4692421.h480e8d1fee0f\prompt.tpl",
                "ad90a88bd424",
            ),
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-work\5.12.3-wb.45538627.gecf7b820.hab444e380f8a\prompt.tpl",
                "26ecfc97ca07",
            ),
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-work\5.9.3-wb.42398134.gd4692421.h480e8d1fee0f\prompt.tpl",
                "43b7bbe796a9",
            ),
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-design\5.12.3-wb.45538627.gecf7b820.hab444e380f8a\prompt.tpl",
                "6344c77a7b6d",
            ),
            (
                r"plugins\cache\workbuddy-builtin\welcomemode-design\5.9.3-wb.42398134.gd4692421.h480e8d1fee0f\prompt.tpl",
                "56985775b58c",
            ),
        ];
        for (rel, expect) in cases {
            let got = sha1_hex(rel.as_bytes());
            assert_eq!(&got[..12], expect, "relative path: {rel}");
        }
    }
}
