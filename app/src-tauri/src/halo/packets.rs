// Packet builders for Halo PixelBar.
// Ported from Seraph310/halo-pixelbar-mcp (MIT). See THIRD_PARTY.md.

use super::constants::{
    layout_bytes, scene_id, scene_name_from_id, CMD_PIXEL_SETTING, CMD_PIXEL_STATE_QUERY,
    CMD_TEXT_QUERY, CMD_TEXT_SET, EDIFIER_DEVICE_TYPE, PACKET_LENGTH, TEXT_MAX_BYTES,
};
use super::layout::segment_graphemes;
use serde::Serialize;

pub fn pad_packet(data: &[u8]) -> Result<[u8; PACKET_LENGTH], String> {
    if data.len() > PACKET_LENGTH {
        return Err(format!("Packet is too large: {} bytes", data.len()));
    }
    let mut out = [0u8; PACKET_LENGTH];
    out[..data.len()].copy_from_slice(data);
    Ok(out)
}

/// Frame: `2E AA ED <cmd> <len_hi> <len_lo> <payload...> <checksum> <zero pad...>`
/// Checksum is sum of bytes from `0xAA` onward, modulo 256.
pub fn edifier_packet(command: u8, payload: &[u8]) -> Result<[u8; PACKET_LENGTH], String> {
    let len = payload.len();
    let mut frame = Vec::with_capacity(6 + len + 1);
    frame.push(0x2E);
    frame.push(0xAA);
    frame.push(EDIFIER_DEVICE_TYPE);
    frame.push(command);
    frame.push(((len >> 8) & 0xFF) as u8);
    frame.push((len & 0xFF) as u8);
    frame.extend_from_slice(payload);

    let sum: u8 = frame[1..].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    frame.push(sum);
    pad_packet(&frame)
}

pub fn truncate_utf8(text: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let working = text.trim();
    if working.is_empty() {
        return Err("Text cannot be empty".into());
    }
    let mut graphemes = segment_graphemes(working);
    let mut joined = graphemes.concat();
    while joined.len() > max_bytes {
        if graphemes.len() <= 1 {
            return Err("Text cannot fit within UTF-8 byte limit".into());
        }
        graphemes.pop();
        joined = graphemes.concat();
    }
    Ok(joined.into_bytes())
}

pub fn build_text_packet(text: &str) -> Result<[u8; PACKET_LENGTH], String> {
    let text_bytes = truncate_utf8(text, TEXT_MAX_BYTES)?;
    let mut payload = Vec::with_capacity(2 + text_bytes.len());
    payload.push(0x00);
    payload.push(text_bytes.len() as u8);
    payload.extend_from_slice(&text_bytes);
    edifier_packet(CMD_TEXT_SET, &payload)
}

pub fn build_layout_packet(layout: &str, rgb: [u8; 3]) -> Result<[u8; PACKET_LENGTH], String> {
    let (scroll, mode) =
        layout_bytes(layout).ok_or_else(|| format!("Unsupported text layout: {layout}"))?;
    edifier_packet(
        CMD_PIXEL_SETTING,
        &[0x01, rgb[0], rgb[1], rgb[2], 0x00, 0x02, scroll, mode, 0xFF],
    )
}

pub fn build_scene_packet(scene: &str, rgb: [u8; 3]) -> Result<[u8; PACKET_LENGTH], String> {
    let id = scene_id(scene).ok_or_else(|| format!("Unsupported scene: {scene}"))?;
    edifier_packet(
        CMD_PIXEL_SETTING,
        &[0x02, rgb[0], rgb[1], rgb[2], 0x00, 0x01, id, 0xFF, 0xFF],
    )
}

pub fn build_pixel_state_query_packet() -> Result<[u8; PACKET_LENGTH], String> {
    edifier_packet(CMD_PIXEL_STATE_QUERY, &[])
}

#[allow(dead_code)]
pub fn build_text_query_packet() -> Result<[u8; PACKET_LENGTH], String> {
    edifier_packet(CMD_TEXT_QUERY, &[0x00])
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedPixelState {
    pub ok: bool,
    pub command: Option<u8>,
    pub scene_id: Option<u8>,
    pub scene: Option<String>,
    pub raw: Vec<u8>,
}

fn infer_scene_id(payload: &[u8]) -> Option<u8> {
    payload.iter().copied().find(|&b| b <= 8)
}

pub fn parse_pixel_state_response(buf: &[u8]) -> ParsedPixelState {
    if buf.is_empty() {
        return ParsedPixelState {
            ok: false,
            command: None,
            scene_id: None,
            scene: None,
            raw: Vec::new(),
        };
    }
    let raw = buf.to_vec();
    let (command, payload) = if raw.len() >= 4 && raw[0] == 0x2F && raw[1] == 0xBB && raw[2] == 0xEC
    {
        let cmd = raw[3];
        let len = if raw.len() > 6 {
            ((raw[4] as usize) << 8) | (raw[5] as usize)
        } else {
            0
        };
        let slice = if len > 0 && 6 + len <= raw.len() {
            &raw[6..6 + len]
        } else if raw.len() > 6 {
            &raw[6..]
        } else {
            &[]
        };
        (Some(cmd), slice)
    } else {
        (None, raw.as_slice())
    };

    let sid = infer_scene_id(payload);
    ParsedPixelState {
        ok: true,
        command,
        scene_id: sid,
        scene: sid.and_then(scene_name_from_id).map(String::from),
        raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_packet_matches_ed_protocol() {
        let pkt = build_text_packet("Hi").unwrap();
        assert_eq!(pkt.len(), PACKET_LENGTH);
        assert_eq!(&pkt[0..6], &[0x2E, 0xAA, 0xED, 0xE8, 0x00, 0x04]);
        assert_eq!(&pkt[6..10], &[0x00, 0x02, b'H', b'i']);
        let expected_sum: u8 = pkt[1..10].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(pkt[10], expected_sum);
        assert!(pkt[11..].iter().all(|&b| b == 0));
    }

    #[test]
    fn layout_and_scene_packets_valid() {
        let layout = build_layout_packet("center", [0x66, 0xAF, 0xFF]).unwrap();
        assert_eq!(&layout[0..6], &[0x2E, 0xAA, 0xED, 0xEF, 0x00, 0x09]);
        assert_eq!(&layout[6..15], &[0x01, 0x66, 0xAF, 0xFF, 0x00, 0x02, 0x00, 0x01, 0xFF]);

        let clock = build_scene_packet("clock", [0x66, 0xAF, 0xFF]).unwrap();
        assert_eq!(&clock[6..15], &[0x02, 0x66, 0xAF, 0xFF, 0x00, 0x01, 0x00, 0xFF, 0xFF]);
    }

    #[test]
    fn parse_pixel_state_extracts_scene() {
        let resp = [0x2F, 0xBB, 0xEC, 0xEE, 0x00, 0x02, 0x09, 0x07];
        let parsed = parse_pixel_state_response(&resp);
        assert!(parsed.ok);
        assert_eq!(parsed.command, Some(0xEE));
        assert_eq!(parsed.scene_id, Some(7));
        assert_eq!(parsed.scene.as_deref(), Some("cyber"));
    }
}
