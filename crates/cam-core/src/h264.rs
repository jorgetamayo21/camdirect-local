use std::borrow::Cow;

pub fn to_annexb(payload: &[u8]) -> Cow<'_, [u8]> {
    if payload.starts_with(b"\x00\x00\x00\x01") || payload.starts_with(b"\x00\x00\x01") {
        return Cow::Borrowed(payload);
    }
    if let Some(converted) = avcc_to_annexb(payload) {
        return Cow::Owned(converted);
    }
    let mut out = Vec::with_capacity(payload.len() + 4);
    out.extend_from_slice(b"\x00\x00\x00\x01");
    out.extend_from_slice(payload);
    Cow::Owned(out)
}

fn avcc_to_annexb(payload: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(payload.len() + 16);
    let mut pos = 0;
    while pos + 4 <= payload.len() {
        let size = u32::from_be_bytes([
            payload[pos],
            payload[pos + 1],
            payload[pos + 2],
            payload[pos + 3],
        ]) as usize;
        if size == 0 || pos + 4 + size > payload.len() {
            return None;
        }
        out.extend_from_slice(b"\x00\x00\x00\x01");
        out.extend_from_slice(&payload[pos + 4..pos + 4 + size]);
        pos += 4 + size;
    }
    if pos == payload.len() {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_annexb() {
        let data = b"\x00\x00\x00\x01\x67rest";
        assert_eq!(to_annexb(data).as_ref(), data);
    }

    #[test]
    fn converts_avcc() {
        let mut data = vec![0, 0, 0, 2];
        data.extend_from_slice(&[0x67, 0x42]);
        assert_eq!(to_annexb(&data).as_ref(), b"\x00\x00\x00\x01\x67\x42");
    }

    #[test]
    fn fallback_prepends_start_code() {
        let data = b"\x67\x42";
        assert_eq!(to_annexb(data).as_ref(), b"\x00\x00\x00\x01\x67\x42");
    }
}
