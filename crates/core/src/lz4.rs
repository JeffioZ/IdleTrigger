//! Minimal LZ4 block decompressor for build-time compressed embedded text.
//!
//! Only build-script outputs verified at compile time are passed here; the
//! implementation stays small, safe, and dependency-free.

pub(crate) fn decompress_utf8(src: &[u8], expected_len: usize) -> String {
    let mut out = Vec::with_capacity(expected_len);
    let mut pos = 0usize;
    while pos < src.len() {
        let token = src[pos];
        pos += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                let extra = src[pos] as usize;
                pos += 1;
                lit_len += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(&src[pos..pos + lit_len]);
        pos += lit_len;
        if pos >= src.len() {
            break;
        }

        let offset = u16::from_le_bytes([src[pos], src[pos + 1]]) as usize;
        pos += 2;

        let mut match_len = (token & 0x0f) as usize + 4;
        if (token & 0x0f) == 15 {
            loop {
                let extra = src[pos] as usize;
                pos += 1;
                match_len += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        let start = out.len() - offset;
        for i in 0..match_len {
            let byte = out[start + i];
            out.push(byte);
        }
    }
    debug_assert_eq!(out.len(), expected_len);
    String::from_utf8(out).expect("embedded UTF-8 text")
}
