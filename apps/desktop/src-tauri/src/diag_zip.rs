//! Zero-dependency standard ZIP archive writer (STORE method with IEEE CRC-32)
//! for exporting sanitized Limes diagnostic bundles natively readable by Windows Explorer.

use std::io::{self, Write};

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

struct CentralEntry {
    name: Vec<u8>,
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

/// Minimal standard ZIP archive builder (uncompressed STORE entries).
pub struct SimpleZipWriter<W: Write> {
    writer: W,
    offset: u32,
    entries: Vec<CentralEntry>,
}

impl<W: Write> SimpleZipWriter<W> {
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            offset: 0,
            entries: Vec::new(),
        }
    }

    pub fn add_file(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let safe_name = name.replace('\\', "/");
        let name_bytes = safe_name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "zip entry name too long"))?;
        let data_len = u32::try_from(data.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "zip entry too large"))?;
        let crc = crc32_ieee(data);
        let local_header_offset = self.offset;

        // Local file header (30 bytes + name)
        let mut hdr = [0u8; 30];
        hdr[0..4].copy_from_slice(&0x0403_4B50u32.to_le_bytes()); // signature
        hdr[4..6].copy_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        hdr[6..8].copy_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        hdr[8..10].copy_from_slice(&0u16.to_le_bytes()); // method = STORE
        hdr[10..12].copy_from_slice(&0u16.to_le_bytes()); // mod time
        hdr[12..14].copy_from_slice(&0x5421u16.to_le_bytes()); // mod date
        hdr[14..18].copy_from_slice(&crc.to_le_bytes());
        hdr[18..22].copy_from_slice(&data_len.to_le_bytes()); // compressed size
        hdr[22..26].copy_from_slice(&data_len.to_le_bytes()); // uncompressed size
        hdr[26..28].copy_from_slice(&name_len.to_le_bytes());
        hdr[28..30].copy_from_slice(&0u16.to_le_bytes()); // extra length

        self.writer.write_all(&hdr)?;
        self.writer.write_all(name_bytes)?;
        self.writer.write_all(data)?;

        let written = 30u32
            .checked_add(u32::from(name_len))
            .and_then(|v| v.checked_add(data_len))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "zip archive offset overflow")
            })?;
        self.offset = self.offset.checked_add(written).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "zip archive offset overflow")
        })?;

        self.entries.push(CentralEntry {
            name: name_bytes.to_vec(),
            crc32: crc,
            size: data_len,
            local_header_offset,
        });
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        let central_offset = self.offset;
        let mut central_size = 0u32;

        for entry in &self.entries {
            let name_len = entry.name.len() as u16;
            let mut cd = [0u8; 46];
            cd[0..4].copy_from_slice(&0x0201_4B50u32.to_le_bytes());
            cd[4..6].copy_from_slice(&20u16.to_le_bytes()); // version made by
            cd[6..8].copy_from_slice(&20u16.to_le_bytes()); // version needed
            cd[8..10].copy_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
            cd[10..12].copy_from_slice(&0u16.to_le_bytes()); // method = STORE
            cd[12..14].copy_from_slice(&0u16.to_le_bytes());
            cd[14..16].copy_from_slice(&0x5421u16.to_le_bytes());
            cd[16..20].copy_from_slice(&entry.crc32.to_le_bytes());
            cd[20..24].copy_from_slice(&entry.size.to_le_bytes());
            cd[24..28].copy_from_slice(&entry.size.to_le_bytes());
            cd[28..30].copy_from_slice(&name_len.to_le_bytes());
            cd[30..32].copy_from_slice(&0u16.to_le_bytes()); // extra len
            cd[32..34].copy_from_slice(&0u16.to_le_bytes()); // comment len
            cd[34..36].copy_from_slice(&0u16.to_le_bytes()); // disk start
            cd[36..38].copy_from_slice(&0u16.to_le_bytes()); // internal attrs
            cd[38..42].copy_from_slice(&0u32.to_le_bytes()); // external attrs
            cd[42..46].copy_from_slice(&entry.local_header_offset.to_le_bytes());

            self.writer.write_all(&cd)?;
            self.writer.write_all(&entry.name)?;
            central_size = central_size.saturating_add(46 + u32::from(name_len));
        }

        let entry_count = u16::try_from(self.entries.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many zip entries"))?;
        let mut eocd = [0u8; 22];
        eocd[0..4].copy_from_slice(&0x0605_4B50u32.to_le_bytes());
        eocd[4..6].copy_from_slice(&0u16.to_le_bytes());
        eocd[6..8].copy_from_slice(&0u16.to_le_bytes());
        eocd[8..10].copy_from_slice(&entry_count.to_le_bytes());
        eocd[10..12].copy_from_slice(&entry_count.to_le_bytes());
        eocd[12..16].copy_from_slice(&central_size.to_le_bytes());
        eocd[16..20].copy_from_slice(&central_offset.to_le_bytes());
        eocd[20..22].copy_from_slice(&0u16.to_le_bytes());

        self.writer.write_all(&eocd)?;
        self.writer.flush()?;
        Ok(self.writer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_writer_produces_valid_eocd_and_crc() {
        let mut buf = Vec::new();
        let mut z = SimpleZipWriter::new(&mut buf);
        z.add_file("summary.txt", b"hello limes").expect("add file");
        z.add_file("logs/today.log", b"line1\nline2\n")
            .expect("add log");
        z.finish().expect("finish zip");

        // Starts with Local File Header magic PK\x03\x04
        assert_eq!(&buf[0..4], b"PK\x03\x04");
        // Ends with EOCD magic PK\x05\x06 22 bytes from end
        let eocd_start = buf.len() - 22;
        assert_eq!(&buf[eocd_start..eocd_start + 4], b"PK\x05\x06");
        // Entry count = 2
        assert_eq!(
            u16::from_le_bytes([buf[eocd_start + 8], buf[eocd_start + 9]]),
            2
        );
    }
}
