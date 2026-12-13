use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SdpInfo {
    pub video_pt: u8,
    pub audio_pt: Option<u8>,
}

impl SdpInfo {
    pub fn parse_lines<'a, I>(lines: I) -> Result<Self>
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mut video_pt = None;
        let mut audio_pt = None;
        for line in lines {
            let Some(rest) = line.strip_prefix("m=") else {
                continue;
            };
            let mut parts = rest.split_whitespace();
            let kind = parts.next().unwrap_or_default();
            let pt = parts
                .next()
                .and_then(|value| value.parse::<u8>().ok())
                .ok_or_else(|| Error::Protocol(format!("payload type inválido en {line}")))?;
            match kind {
                "video" => video_pt = Some(pt),
                "audio" => audio_pt = Some(pt),
                _ => {}
            }
        }
        Ok(Self {
            video_pt: video_pt
                .ok_or_else(|| Error::Protocol("SDP sin stream de vídeo".to_string()))?,
            audio_pt,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_video_and_audio() {
        let info = SdpInfo::parse_lines([
            "Session: 8",
            "m=video 96 H264/90000/640/360",
            "m=audio 104 AAC/8000/2",
        ])
        .expect("sdp");
        assert_eq!(info.video_pt, 96);
        assert_eq!(info.audio_pt, Some(104));
    }

    #[test]
    fn rejects_missing_video() {
        assert!(SdpInfo::parse_lines(["m=audio 104 AAC/8000/2"]).is_err());
    }
}
