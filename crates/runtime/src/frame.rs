//! Provisional (ADR 0046, section 3.3): the frame that carries a JSON document beside bytes in one buffer (the WASM ABI and the
//! framed mode of `layout-command`): `u32 jsonLength` (little-endian), the JSON, zero padding to a multiple of 8, then the
//! bytes (their length is the rest). All arithmetic is in `u64`; a frame is at most 4 GiB minus 1, as the answer of `lw_run` is.

/// The JSON text and the bytes of a frame, or why the buffer is not one.
pub fn split(frame: &[u8]) -> Result<(&str, &[u8]), String> {
    let Some(head) = frame.get(..4) else {
        return Err("a frame starts with the length of its JSON (4 bytes)".into());
    };
    let json = u64::from(u32::from_le_bytes([head[0], head[1], head[2], head[3]]));
    let json_end = 4 + json;
    let bytes_at = json_end.div_ceil(8) * 8;
    // A frame with no bytes may end right after the JSON.
    if json_end > frame.len() as u64 {
        return Err("the frame is shorter than its JSON".into());
    }
    let (json_end, rest) = (json_end as usize, bytes_at.min(frame.len() as u64) as usize);
    if frame[json_end..rest].iter().any(|b| *b != 0) {
        return Err("the padding of a frame is not zero".into());
    }
    if bytes_at > frame.len() as u64 {
        return Ok((text(&frame[4..json_end])?, &[]));
    }
    Ok((text(&frame[4..json_end])?, &frame[rest..]))
}

fn text(json: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(json).map_err(|_| "the JSON of a frame is not UTF-8".to_string())
}

/// A frame of `json` and `bytes`; `None` when it would pass 4 GiB minus 1.
pub fn join(json: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let json_end = 4 + json.len() as u64;
    let bytes_at = json_end.div_ceil(8) * 8;
    let total = bytes_at + bytes.len() as u64;
    if json.len() as u64 > u64::from(u32::MAX) || total > u64::from(u32::MAX) {
        return None;
    }
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    out.resize(bytes_at as usize, 0);
    out.extend_from_slice(bytes);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_round_trips_and_refuses_what_is_not_one() {
        for json in ["{}", "{\"op\":\"export\"}", "x"] {
            for bytes in [&b""[..], &b"abc"[..], &[7u8; 64][..]] {
                let frame = join(json, bytes).unwrap();
                assert_eq!(split(&frame).unwrap(), (json, bytes));
            }
        }
        assert!(split(&[]).is_err());
        assert!(split(&[9, 0, 0, 0, b'{']).is_err());
        let mut frame = join("{}", b"abc").unwrap();
        frame[7] = 1;
        assert!(split(&frame).is_err());
        assert!(split(&[2, 0, 0, 0, 0xFF, 0xFE]).is_err());
        // A length that would overflow a 32-bit sum is a refusal, not a wrap.
        assert!(split(&[0xFF, 0xFF, 0xFF, 0xFF, 1, 2, 3]).is_err());
    }
}
