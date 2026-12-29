//! Convert an owned clipboard snapshot into a new file on a background worker.

use std::{
    fs::OpenOptions,
    io::{ErrorKind, Write},
    path::PathBuf,
};

use url::Url;

pub enum Payload {
    Image(super::clip_image::ClipboardImage),
    Text(String),
    Table(String),
}

/// Visit complete TSV fields without allocating a second copy during detection.
/// Quoted fields retain their outer quotes and escaped quotes, which CSV also accepts.
fn visit_tsv(text: &str, mut visit: impl FnMut(&str, bool)) -> Option<bool> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let bytes = text.as_bytes();
    let mut pos = 0;
    let mut width = None;
    let mut has_first_column = false;

    while pos < bytes.len() {
        let mut columns = 0;
        loop {
            let start = pos;
            let quoted = bytes.get(pos) == Some(&b'"');
            if quoted {
                pos += 1;
                loop {
                    match *bytes.get(pos)? {
                        b'"' if bytes.get(pos + 1) == Some(&b'"') => pos += 2,
                        b'"' => {
                            pos += 1;
                            break;
                        }
                        _ => pos += 1,
                    }
                }
            } else {
                while pos < bytes.len() && !matches!(bytes[pos], b'\t' | b'\r' | b'\n') {
                    pos += 1;
                }
            }

            // ASCII separators and quotes always lie on UTF-8 character boundaries.
            let field = &text[start..pos];
            if columns == 0 {
                let value = if quoted {
                    &field[1..field.len() - 1]
                } else {
                    field
                };
                has_first_column |= !value.trim().is_empty();
            }
            columns += 1;
            match bytes.get(pos).copied() {
                Some(b'\t') => {
                    visit(field, false);
                    pos += 1;
                }
                Some(b'\r' | b'\n') | None => {
                    visit(field, true);
                    if pos < bytes.len() {
                        let cr = bytes[pos] == b'\r';
                        pos += 1;
                        if cr && bytes.get(pos) == Some(&b'\n') {
                            pos += 1;
                        }
                    }
                    break;
                }
                // A closing quote must be followed by a delimiter or the end of input.
                _ => return None,
            }
        }
        if columns < 2 || width.is_some_and(|expected| expected != columns) {
            return None;
        }
        width = Some(columns);
    }
    width.map(|_| has_first_column)
}

pub fn is_table(text: &str) -> bool {
    // A rectangular block made entirely of tab-indented lines is ambiguous.
    // Prefer plain text if every first column is empty.
    text.contains('\t') && visit_tsv(text, |_, _| {}) == Some(true)
}

fn csv_bytes(text: &str) -> Result<Vec<u8>, String> {
    let mut csv = String::with_capacity(text.len().saturating_add(3));
    csv.push('\u{feff}');
    visit_tsv(text, |field, row_end| {
        if field.starts_with('"') || !field.contains([',', '"']) {
            csv.push_str(field);
        } else {
            csv.push('"');
            for ch in field.chars() {
                if ch == '"' {
                    csv.push('"');
                }
                csv.push(ch);
            }
            csv.push('"');
        }
        csv.push_str(if row_end { "\r\n" } else { "," });
    })
    .ok_or_else(|| "無法建立 CSV，請確認表格的欄數和引號是否完整。".to_owned())?;
    Ok(csv.into_bytes())
}

/// Only serialize a parsed web address into the single URL entry of the shortcut.
fn web_shortcut(text: &str) -> Option<Vec<u8>> {
    let (scheme, rest) = text.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || rest.is_empty()
        || rest.starts_with(['/', '?', '#'])
        || text
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || text.as_bytes().windows(3).any(|part| {
            part[0] == b'%'
                && part[1] == b'0'
                && matches!(part[2], b'0' | b'a' | b'A' | b'd' | b'D')
        })
    {
        return None;
    }

    let url = Url::parse(text).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(format!("[InternetShortcut]\r\nURL={url}\r\n").into_bytes())
}

pub fn save(payload: Payload, dir: PathBuf) -> Result<(String, PathBuf), String> {
    let (stem, ext, bytes) = match payload {
        Payload::Image(image) => ("Screenshot", "png", super::clip_image::encode_png(image)?),
        Payload::Text(text) => match web_shortcut(&text) {
            Some(shortcut) => ("Website", "url", shortcut),
            None => ("Text", "txt", text.into_bytes()),
        },
        Payload::Table(text) => ("Table", "csv", csv_bytes(&text)?),
    };

    // Atomically reserve a name even if multiple paste operations run concurrently.
    for index in 1..=u32::MAX {
        let name = format!("{stem}_{index:03}.{ext}");
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&name))
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("無法建立 {name}，{error}")),
        };
        file.write_all(&bytes)
            .map_err(|error| format!("寫入 {name} 失敗，檔案可能不完整。{error}"))?;
        return Ok((format!("已建立 {name}"), dir.join(&name)));
    }
    Err(format!("無法建立 {stem}_001.{ext}，可用的檔名編號已用盡。"))
}
