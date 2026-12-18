//! Offline ISO/IEC 18004 QR Code SVG generator for one-time 120s device pairing payloads.

use qrcode::{Color, EcLevel, QrCode};

/// Encodes `payload` into a crisp, zero-dependency inline SVG QR code suitable for
/// rendering directly in the desktop pairing modal and scanning by Android/iOS cameras.
pub fn encode_qr_svg(payload: &str) -> Result<String, String> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::M)
        .map_err(|e| format!("failed to generate QR code: {e}"))?;

    let width = code.width();
    let quiet = 3usize;
    let total = width + quiet * 2;
    let mut path_data = String::with_capacity(width * width * 6);

    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == Color::Dark {
                let gx = x + quiet;
                let gy = y + quiet;
                path_data.push_str(&format!("M{gx},{gy}h1v1h-1z"));
            }
        }
    }

    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {total} {total}\" shape-rendering=\"crispEdges\">\
<rect width=\"{total}\" height=\"{total}\" fill=\"#FFFFFF\"/>\
<path d=\"{path_data}\" fill=\"#111827\"/>\
</svg>"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_pairing_payload_to_svg() {
        let svg = encode_qr_svg("{\"v\":1,\"u\":\"abcd\",\"s\":\"1234\"}").expect("qr svg");
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("<path d=\"M"));
        assert!(svg.ends_with("</svg>"));
    }
}
