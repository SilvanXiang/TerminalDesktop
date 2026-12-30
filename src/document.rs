use anyhow::{Context, Result, bail, ensure};
use quick_xml::{Reader, events::Event};
use std::{
    fmt::Write,
    io::{Cursor, Read},
};

const XML_LIMIT: u64 = 16 << 20;
pub fn word(bytes: Vec<u8>) -> Result<String> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).context("Invalid or encrypted Word package")?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .context("Word document body not found")?
        .take(XML_LIMIT + 1)
        .read_to_string(&mut xml)?;
    ensure!(xml.len() <= XML_LIMIT as usize, "Word XML exceeds 16 MiB");
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().expand_empty_elements = true;
    let mut out = String::new();
    let mut inside = false;
    let mut deleted = 0usize;
    let mut body = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) => match e.local_name().as_ref() {
                "body" => body = true,
                "del" | "moveFrom" => deleted += 1,
                "t" => inside = deleted == 0,
                "tab" if deleted == 0 => out.push('\t'),
                "br" | "cr" if deleted == 0 => out.push('\n'),
                "drawing" if deleted == 0 => out.push_str("[image]"),
                _ => (),
            },
            Event::Text(t) if inside => out.push_str(&t),
            Event::CData(t) if inside => out.push_str(&t),
            Event::GeneralRef(r) if inside => {
                if let Some(c) = r.resolve_char_ref()? {
                    out.push(c)
                } else {
                    out.push_str(
                        quick_xml::escape::resolve_xml_entity(&r).context("Unknown XML entity")?,
                    )
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "t" => inside = false,
                "del" | "moveFrom" => deleted -= 1,
                "p" if deleted == 0 => out.push('\n'),
                "tc" if deleted == 0 => {
                    if out.ends_with('\n') {
                        out.pop();
                    }
                    out.push('\t')
                }
                "tr" if deleted == 0 => {
                    if out.ends_with('\t') {
                        out.pop();
                    }
                    out.push('\n')
                }
                _ => (),
            },
            Event::DocType(_) => bail!("Unsupported document type declaration"),
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(body, "Missing Word body");
    Ok(out)
}
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (i, chunk) in bytes.chunks(16).enumerate() {
        write!(out, "{:08X}  ", i * 16).unwrap();
        for b in chunk {
            write!(out, "{b:02X} ").unwrap()
        }
        out.push_str(&"   ".repeat(16 - chunk.len()));
        out.push(' ');
        for &b in chunk {
            out.push(if (32..127).contains(&b) {
                b as char
            } else {
                '.'
            })
        }
        out.push('\n')
    }
    out
}
