use crate::error::{Error, Result};

#[derive(Debug, Clone)]
pub struct RtpPacket {
    pub payload_type: u8,
    pub marker: bool,
    pub sequence: u16,
    pub timestamp: u32,
    pub payload: Vec<u8>,
}

impl RtpPacket {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 12 {
            return Err(Error::Protocol("RTP demasiado corto".to_string()));
        }
        let version = data[0] >> 6;
        if version != 2 {
            return Err(Error::Protocol(format!("RTP version {version}")));
        }
        let csrc_count = usize::from(data[0] & 0x0F);
        let has_extension = data[0] & 0x10 != 0;
        let marker = data[1] & 0x80 != 0;
        let payload_type = data[1] & 0x7F;
        let sequence = u16::from_be_bytes([data[2], data[3]]);
        let timestamp = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        let mut offset = 12 + 4 * csrc_count;
        if has_extension {
            if data.len() < offset + 4 {
                return Err(Error::Protocol("RTP extension truncada".to_string()));
            }
            let words = u16::from_be_bytes([data[offset + 2], data[offset + 3]]);
            offset += 4 + 4 * usize::from(words);
        }
        if offset > data.len() {
            return Err(Error::Protocol("RTP payload fuera de rango".to_string()));
        }
        Ok(Self {
            payload_type,
            marker,
            sequence,
            timestamp,
            payload: data[offset..].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_header() {
        let mut packet = vec![0x80, 96, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0];
        packet.extend_from_slice(b"abc");
        let parsed = RtpPacket::parse(&packet).expect("rtp");
        assert_eq!(parsed.payload_type, 96);
        assert_eq!(parsed.sequence, 1);
        assert_eq!(parsed.timestamp, 2);
        assert_eq!(parsed.payload, b"abc");
    }

    #[test]
    fn skips_csrc_and_extension() {
        let mut packet = vec![0x91, 104, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0];
        packet.extend_from_slice(&[0, 0, 0, 0]);
        packet.extend_from_slice(&[0xBE, 0xDE, 0, 1]);
        packet.extend_from_slice(&[0, 0, 0, 0]);
        packet.extend_from_slice(b"xyz");
        let parsed = RtpPacket::parse(&packet).expect("rtp");
        assert_eq!(parsed.payload_type, 104);
        assert_eq!(parsed.payload, b"xyz");
    }
}
