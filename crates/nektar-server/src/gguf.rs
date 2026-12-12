//! A reader for a GGUF file's header: the key/value pairs before its tensors, where a model
//! says what it is (architecture, size, quantization, trained context, chat template). The
//! tensors aren't read, so a 17 GB model's header takes a few megabytes of reading, most of it
//! the tokenizer's vocabulary, which is skipped.
//!
//! The format: "GGUF", a version (2 or 3), the tensor count and the key/value count (u64s), then
//! each pair as a string key, a u32 type and the value, little-endian. Strings are a u64 length
//! and UTF-8 bytes; arrays are an element type, a u64 count and the elements.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use serde_json::{Value, json};

/// Arrays longer than this (a vocabulary, its scores and merges) are skipped, not kept.
const KEPT_ARRAY_LEN: u64 = 64;
/// No key, and no string a model needs, is longer: a chat template is tens of kilobytes.
const MAX_STRING: u64 = 16 << 20;
/// More pairs than any model has; a corrupt count would otherwise read on and on.
const MAX_PAIRS: u64 = 1 << 20;

/// A GGUF file's header.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: u32,
    pub tensor_count: u64,
    /// Each key's value, as JSON; a long array is `{"skipped_array": its length}`.
    pub meta: BTreeMap<String, Value>,
}

impl Header {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.meta.get(key)?.as_str()
    }

    pub fn u64(&self, key: &str) -> Option<u64> {
        self.meta.get(key)?.as_u64()
    }
}

/// Reads the header of the file at `path`.
pub fn read(path: &Path) -> io::Result<Header> {
    read_from(BufReader::with_capacity(1 << 16, File::open(path)?))
}

/// Reads a header from the start of a GGUF file.
pub fn read_from(mut reader: impl Read) -> io::Result<Header> {
    let mut magic = [0; 4];
    reader.read_exact(&mut magic)?;
    if &magic != b"GGUF" {
        return Err(invalid("not a GGUF file"));
    }
    let version = read_u32(&mut reader)?;
    if !(2..=3).contains(&version) {
        return Err(invalid(format!("GGUF version {version}, not 2 or 3")));
    }
    let tensor_count = read_u64(&mut reader)?;
    let pairs = read_u64(&mut reader)?;
    if pairs > MAX_PAIRS {
        return Err(invalid(format!("{pairs} key/value pairs")));
    }
    let mut meta = BTreeMap::new();
    for _ in 0..pairs {
        let key = read_string(&mut reader)?;
        let kind = read_u32(&mut reader)?;
        let value = read_value(&mut reader, kind)?;
        meta.insert(key, value);
    }
    Ok(Header {
        version,
        tensor_count,
        meta,
    })
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read_array<const N: usize>(reader: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    Ok(u32::from_le_bytes(read_array(reader)?))
}

fn read_u64(reader: &mut impl Read) -> io::Result<u64> {
    Ok(u64::from_le_bytes(read_array(reader)?))
}

fn read_string(reader: &mut impl Read) -> io::Result<String> {
    let len = read_u64(reader)?;
    if len > MAX_STRING {
        return Err(invalid(format!("a string of {len} bytes")));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or_default());
    reader.take(len).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    // a model's own strings are UTF-8; a stray byte shouldn't make the whole file unreadable
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The value types, by number.
const STRING: u32 = 8;
const ARRAY: u32 = 9;

fn read_value(reader: &mut impl Read, kind: u32) -> io::Result<Value> {
    Ok(match kind {
        0 => json!(u8::from_le_bytes(read_array(reader)?)),
        1 => json!(i8::from_le_bytes(read_array(reader)?)),
        2 => json!(u16::from_le_bytes(read_array(reader)?)),
        3 => json!(i16::from_le_bytes(read_array(reader)?)),
        4 => json!(read_u32(reader)?),
        5 => json!(i32::from_le_bytes(read_array(reader)?)),
        6 => json!(f32::from_le_bytes(read_array(reader)?)),
        7 => json!(read_array::<1>(reader)?[0] != 0),
        STRING => json!(read_string(reader)?),
        ARRAY => {
            let element = read_u32(reader)?;
            let len = read_u64(reader)?;
            if element == ARRAY {
                return Err(invalid("an array of arrays"));
            }
            if len > KEPT_ARRAY_LEN {
                skip_elements(reader, element, len)?;
                return Ok(json!({"skipped_array": len}));
            }
            let mut items = Vec::with_capacity(usize::try_from(len).unwrap_or_default());
            for _ in 0..len {
                items.push(read_value(reader, element)?);
            }
            Value::Array(items)
        }
        10 => json!(read_u64(reader)?),
        11 => json!(i64::from_le_bytes(read_array(reader)?)),
        12 => json!(f64::from_le_bytes(read_array(reader)?)),
        other => return Err(invalid(format!("value type {other}"))),
    })
}

/// The size of one element of a fixed-size type.
fn fixed_size(kind: u32) -> Option<u64> {
    match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

fn skip_elements(reader: &mut impl Read, kind: u32, len: u64) -> io::Result<()> {
    if let Some(size) = fixed_size(kind) {
        let bytes = len
            .checked_mul(size)
            .ok_or_else(|| invalid("an array too large"))?;
        let skipped = io::copy(&mut reader.take(bytes), &mut io::sink())?;
        return if skipped == bytes {
            Ok(())
        } else {
            Err(io::ErrorKind::UnexpectedEof.into())
        };
    }
    if kind != STRING {
        return Err(invalid(format!("an array of value type {kind}")));
    }
    for _ in 0..len {
        let bytes = read_u64(reader)?;
        if bytes > MAX_STRING {
            return Err(invalid(format!("a string of {bytes} bytes")));
        }
        let skipped = io::copy(&mut reader.take(bytes), &mut io::sink())?;
        if skipped != bytes {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(())
}

/// The name llama.cpp gives a `general.file_type` (`llama_ftype` in llama.h).
pub fn file_type_name(file_type: u64) -> Option<&'static str> {
    Some(match file_type {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4_MOE",
        39 => "NVFP4",
        40 => "Q1_0",
        41 => "Q2_0",
        42 => "F8_E4M3",
        _ => return None,
    })
}

/// Handmade GGUF headers, for the tests here and elsewhere.
#[cfg(test)]
pub mod testing {
    use serde_json::Value;

    /// A GGUF file's start: the header with these pairs and no tensors. Numbers are written as
    /// u32 when they fit, else u64; arrays of strings or of u32s.
    pub fn header(pairs: &[(&str, Value)]) -> Vec<u8> {
        let mut out = b"GGUF".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend((pairs.len() as u64).to_le_bytes());
        for (key, value) in pairs {
            string(&mut out, key);
            match value {
                Value::Array(items) => {
                    out.extend(9u32.to_le_bytes());
                    let element = if items.first().is_some_and(Value::is_string) {
                        8u32
                    } else {
                        4
                    };
                    out.extend(element.to_le_bytes());
                    out.extend((items.len() as u64).to_le_bytes());
                    for item in items {
                        scalar(&mut out, item, false);
                    }
                }
                other => scalar(&mut out, other, true),
            }
        }
        out
    }

    fn string(out: &mut Vec<u8>, text: &str) {
        out.extend((text.len() as u64).to_le_bytes());
        out.extend(text.as_bytes());
    }

    fn scalar(out: &mut Vec<u8>, value: &Value, typed: bool) {
        let mut kind = |k: u32| {
            if typed {
                out.extend(k.to_le_bytes());
            }
        };
        match value {
            Value::String(text) => {
                kind(8);
                string(out, text);
            }
            Value::Bool(b) => {
                kind(7);
                out.push(u8::from(*b));
            }
            // in an array, every element is a u32 (the array's type says so)
            Value::Number(n) => {
                let n = n.as_u64().expect("tests write whole numbers");
                match u32::try_from(n) {
                    Ok(small) => {
                        kind(4);
                        out.extend(small.to_le_bytes());
                    }
                    Err(_) => {
                        kind(10);
                        out.extend(n.to_le_bytes());
                    }
                }
            }
            other => panic!("not written in tests: {other}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::header;
    use super::*;

    #[test]
    fn reads_the_pairs() {
        let bytes = header(&[
            ("general.architecture", json!("gemma4")),
            ("general.file_type", json!(15)),
            ("gemma4.context_length", json!(262_144)),
            ("gemma4.expert_count", json!(128)),
            ("general.size", json!(30_000_000_000u64)),
            ("tokenizer.ggml.add_bos_token", json!(true)),
            ("general.tags", json!(["text-generation", "vision"])),
        ]);
        let header = read_from(&bytes[..]).unwrap();
        assert_eq!(header.version, 3);
        assert_eq!(header.str("general.architecture"), Some("gemma4"));
        assert_eq!(header.u64("general.file_type"), Some(15));
        assert_eq!(header.u64("gemma4.context_length"), Some(262_144));
        assert_eq!(header.u64("general.size"), Some(30_000_000_000));
        assert_eq!(header.meta["tokenizer.ggml.add_bos_token"], json!(true));
        assert_eq!(
            header.meta["general.tags"],
            json!(["text-generation", "vision"])
        );
    }

    #[test]
    fn skips_a_vocabulary() {
        let tokens: Vec<Value> = (0..1000).map(|i| json!(format!("tok{i}"))).collect();
        let scores: Vec<Value> = (0..1000).map(|i| json!(i)).collect();
        let bytes = header(&[
            ("tokenizer.ggml.tokens", Value::Array(tokens)),
            ("tokenizer.ggml.token_type", Value::Array(scores)),
            ("general.name", json!("after the vocabulary")),
        ]);
        let header = read_from(&bytes[..]).unwrap();
        assert_eq!(
            header.meta["tokenizer.ggml.tokens"],
            json!({"skipped_array": 1000})
        );
        assert_eq!(
            header.meta["tokenizer.ggml.token_type"],
            json!({"skipped_array": 1000})
        );
        assert_eq!(header.str("general.name"), Some("after the vocabulary"));
    }

    #[test]
    fn refuses_what_isnt_a_gguf_header() {
        assert!(read_from(&b"PK\x03\x04 a zip"[..]).is_err());
        let mut wrong_version = header(&[]);
        wrong_version[4] = 9;
        assert!(read_from(&wrong_version[..]).is_err());
        let cut = header(&[("general.name", json!("a long name"))]);
        assert!(read_from(&cut[..cut.len() - 3]).is_err(), "cut short");
        let mut huge = header(&[("general.name", json!("x"))]);
        // the key's length, made enormous
        huge[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(read_from(&huge[..]).is_err());
    }

    #[test]
    fn names_file_types_as_llama_cpp_does() {
        assert_eq!(file_type_name(15), Some("Q4_K_M"));
        assert_eq!(file_type_name(7), Some("Q8_0"));
        assert_eq!(file_type_name(32), Some("BF16"));
        assert_eq!(file_type_name(4), None, "removed from llama.cpp");
    }
}
