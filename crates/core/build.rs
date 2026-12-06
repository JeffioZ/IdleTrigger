//! Compile the editable JSON locales into one shared-key table and LZ4-compress
//! embedded text assets (locales + example config template) at build time.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::PathBuf;

fn locale(name: &str) -> BTreeMap<String, String> {
    let path = format!("locales/{name}.json");
    println!("cargo:rerun-if-changed={path}");
    serde_json::from_slice(&std::fs::read(&path).expect("read locale"))
        .unwrap_or_else(|error| panic!("invalid string map in {path}: {error}"))
}

/// High-compression LZ4 block encoder (build-time only, ~64 KiB window).
fn lz4_compress(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() / 2);
    let len = src.len();
    if len == 0 {
        return out;
    }

    // Hash-chain table (head + prev) for thorough longest-match search.
    const HASH_BITS: usize = 15;
    const HASH_SIZE: usize = 1 << HASH_BITS;
    const MAX_DIST: usize = 65_535;
    const MAX_CHAIN: usize = 64;
    const MIN_MATCH: usize = 4;

    let mut head = vec![u32::MAX; HASH_SIZE];
    let mut prev = vec![u32::MAX; len];

    let hash4 = |i: usize| -> usize {
        let v = u32::from_le_bytes([src[i], src[i + 1], src[i + 2], src[i + 3]]);
        ((v.wrapping_mul(2_654_435_761)) >> (32 - HASH_BITS)) as usize
    };

    let push_len = |out: &mut Vec<u8>, mut extra: usize| {
        while extra >= 255 {
            out.push(255);
            extra -= 255;
        }
        out.push(extra as u8);
    };

    let mut anchor = 0usize;
    let mut pos = 0usize;
    let limit = len.saturating_sub(MIN_MATCH);

    while pos <= limit {
        let h = hash4(pos);
        let mut cand = head[h];
        prev[pos] = cand;
        head[h] = pos as u32;

        let mut best_len = MIN_MATCH - 1;
        let mut best_off = 0usize;
        let mut steps = 0usize;

        while cand != u32::MAX && steps < MAX_CHAIN {
            let c = cand as usize;
            let dist = pos - c;
            if dist > MAX_DIST {
                break;
            }
            if pos + best_len < len && src[c + best_len] == src[pos + best_len] {
                let mut m = 0usize;
                while pos + m < len && src[c + m] == src[pos + m] {
                    m += 1;
                }
                if m > best_len {
                    best_len = m;
                    best_off = dist;
                }
            }
            cand = prev[c];
            steps += 1;
        }

        if best_len >= MIN_MATCH {
            let lit_len = pos - anchor;
            let match_extra = best_len - MIN_MATCH;
            let token = ((lit_len.min(15) as u8) << 4) | (match_extra.min(15) as u8);
            out.push(token);
            if lit_len >= 15 {
                push_len(&mut out, lit_len - 15);
            }
            out.extend_from_slice(&src[anchor..pos]);
            out.extend_from_slice(&(best_off as u16).to_le_bytes());
            if match_extra >= 15 {
                push_len(&mut out, match_extra - 15);
            }

            let next = pos + best_len;
            let mut i = pos + 1;
            while i < next && i <= limit {
                let hi = hash4(i);
                prev[i] = head[hi];
                head[hi] = i as u32;
                i += 1;
            }
            pos = next;
            anchor = next;
        } else {
            pos += 1;
        }
    }

    // Trailing literals.
    let lit_len = len - anchor;
    if lit_len > 0 {
        out.push((lit_len.min(15) as u8) << 4);
        if lit_len >= 15 {
            push_len(&mut out, lit_len - 15);
        }
        out.extend_from_slice(&src[anchor..]);
    }
    out
}

fn lz4_verify(compressed: &[u8], original: &[u8]) {
    let mut out = Vec::with_capacity(original.len());
    let mut pos = 0usize;
    while pos < compressed.len() {
        let token = compressed[pos];
        pos += 1;
        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                let extra = compressed[pos] as usize;
                pos += 1;
                lit_len += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(&compressed[pos..pos + lit_len]);
        pos += lit_len;
        if pos >= compressed.len() {
            break;
        }
        let offset = u16::from_le_bytes([compressed[pos], compressed[pos + 1]]) as usize;
        pos += 2;
        let mut match_len = (token & 0x0f) as usize + 4;
        if (token & 0x0f) == 15 {
            loop {
                let extra = compressed[pos] as usize;
                pos += 1;
                match_len += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        let start = out.len() - offset;
        for i in 0..match_len {
            let b = out[start + i];
            out.push(b);
        }
    }
    assert_eq!(out, original, "LZ4 round-trip verification failed");
}

fn main() {
    let en = locale("en");
    let zh = locale("zh-CN");
    assert!(en.keys().eq(zh.keys()), "locale keys must match");

    // Each record stores the start of key / English / Chinese / next record.
    // Byte offsets avoid three fat pointers and relocations per translation.
    let mut text = String::new();
    let mut index = String::from("const ENTRIES: &[[u32; 4]] = &[\n");
    for (key, english) in &en {
        let start = text.len();
        text.push_str(key);
        let english_start = text.len();
        text.push_str(english);
        let chinese_start = text.len();
        text.push_str(&zh[key]);
        writeln!(
            index,
            "    [{start}, {english_start}, {chinese_start}, {}],",
            text.len()
        )
        .unwrap();
    }
    assert!(
        u32::try_from(text.len()).is_ok(),
        "locale table is too large"
    );
    index.push_str("];\n");
    writeln!(index, "const LOCALES_LEN: usize = {};", text.len()).unwrap();

    let locales_lz4 = lz4_compress(text.as_bytes());
    lz4_verify(&locales_lz4, text.as_bytes());

    let template_path = "../../IdleTrigger.example.toml";
    println!("cargo:rerun-if-changed={template_path}");
    let template = std::fs::read(template_path).expect("read example config template");
    let template_lz4 = lz4_compress(&template);
    lz4_verify(&template_lz4, &template);

    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(output.join("locales.lz4"), &locales_lz4).expect("write locales.lz4");
    std::fs::write(output.join("locales.rs"), index).expect("write locale index");
    std::fs::write(output.join("template.lz4"), &template_lz4).expect("write template.lz4");
    std::fs::write(
        output.join("template.rs"),
        format!("const TEMPLATE_LEN: usize = {};\n", template.len()),
    )
    .expect("write template.rs");
}
