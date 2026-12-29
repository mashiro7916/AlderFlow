//! One record per file in a result group. Peer numbers are local to that group.
use super::{Kind, LABELS, Span, clock};
use crate::space::{Catalog, Duplicates};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{self, BufWriter, Write},
    path::PathBuf,
};

// Keep spreadsheet programs from interpreting a filename or decoder message as a formula.
fn csv_line(w: &mut dyn Write, items: &[String]) -> io::Result<()> {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            w.write_all(b",")?;
        }
        let prefix = if item.trim_start().starts_with(['=', '+', '-', '@']) {
            "'"
        } else {
            ""
        };
        write!(w, "\"{}{}\"", prefix, item.replace('"', "\"\""))?;
    }
    w.write_all(b"\r\n")
}

fn span_text(s: Span) -> String {
    format!(
        "{}–{} ／ {}（{:.2}%）",
        clock(s.from),
        clock(s.to),
        clock(s.duration),
        s.coverage()
    )
}

pub(super) fn write_results(w: &mut dyn Write, data: &Catalog, d: &Duplicates) -> io::Result<()> {
    w.write_all(&[0xef, 0xbb, 0xbf])?;
    csv_line(
        w,
        &[
            "判定",
            "群組編號",
            "組內編號",
            "組內檔案數",
            "檔案類別",
            "檔案路徑",
            "位元組",
            "直接相符的組內編號",
            "判定原因",
            "相似度 (%)",
            "本檔片段／總長（覆蓋率）",
            "對方片段／總長（覆蓋率）",
        ]
        .map(String::from),
    )?;

    let mut record = |tab: usize,
                      group: usize,
                      number: usize,
                      count: usize,
                      file_id: usize,
                      details: [String; 5]|
     -> io::Result<()> {
        let file = &data.rows[file_id];
        let id = |v: usize| if v == 0 { String::new() } else { v.to_string() };
        let mut row = vec![
            LABELS[tab].to_owned(),
            id(group),
            id(number),
            id(count),
            Kind::of(&file.path).label().to_owned(),
            file.path.display().to_string(),
            file.size.to_string(),
        ];
        row.extend(details);
        csv_line(w, &row)
    };

    for (g, group) in d.groups.iter().enumerate() {
        for (n, &file) in group.iter().enumerate() {
            record(
                0,
                g + 1,
                n + 1,
                group.len(),
                file,
                [
                    "同組其餘檔案".into(),
                    "檔案大小、完整 SHA-256 及逐位元組比對一致".into(),
                    "100.00".into(),
                    String::new(),
                    String::new(),
                ],
            )?;
        }
    }
    for tab in 1..=4 {
        let grouped = &d.report.grouped[tab];
        let pairs = &d.report.tabs[tab];
        for (g, group) in grouped.groups.iter().enumerate() {
            let numbers: HashMap<_, _> =
                group.iter().enumerate().map(|(n, &i)| (i, n + 1)).collect();
            for (n, &file) in group.iter().enumerate() {
                // Group connectivity is not evidence of a direct match. Only actual
                // links are exported, including distinct matching spans for a peer.
                let mut links: Vec<_> = grouped
                    .links(file)
                    .iter()
                    .map(|&index| {
                        let pair = &pairs[index];
                        (numbers[&pair.other(file)], pair)
                    })
                    .collect();
                links.sort_by_key(|&(peer, _)| peer);
                let mut peers = Vec::new();
                let mut reasons = Vec::new();
                let mut scores = Vec::new();
                let mut local = Vec::new();
                let mut remote = Vec::new();
                let mut last = None;
                for &(peer, pair) in &links {
                    if last != Some(peer) {
                        peers.push(format!("#{peer}"));
                        last = Some(peer);
                    }
                    let tag = if links.len() > 1 {
                        format!("#{peer} ")
                    } else {
                        String::new()
                    };
                    reasons.push(format!("{tag}{}", pair.reason));
                    if let Some(score) = pair.score {
                        scores.push(format!("{tag}{score:.2}"));
                    }
                    if let Some(spans) = pair.spans {
                        let side = usize::from(pair.right == file);
                        local.push(format!("{tag}{}", span_text(spans[side])));
                        remote.push(format!("{tag}{}", span_text(spans[1 - side])));
                    }
                }
                let reason = match links.first() {
                    Some((_, first)) if links.iter().all(|(_, p)| p.reason == first.reason) => {
                        first.reason.clone()
                    }
                    _ => reasons.join("；"),
                };
                record(
                    tab,
                    g + 1,
                    n + 1,
                    group.len(),
                    file,
                    [
                        peers.join("、"),
                        reason,
                        scores.join("；"),
                        local.join("；"),
                        remote.join("；"),
                    ],
                )?;
            }
        }
    }
    for (i, reason) in &d.report.issues {
        record(
            5,
            0,
            0,
            0,
            *i,
            [
                String::new(),
                reason.clone(),
                String::new(),
                String::new(),
                String::new(),
            ],
        )?;
    }
    Ok(())
}

pub fn export(data: &Catalog, d: &Duplicates) -> Result<PathBuf, String> {
    let folder = crate::storage::data_dir()
        .ok_or("找不到 AlderFlow 資料目錄")?
        .join("Exports");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let stamp = crate::space::now();
    let mut seq = 0u32;
    let (path, file) = loop {
        let path = folder.join(format!("AlderFlow-重複比對-{stamp}-{seq:02}.csv"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => seq += 1,
            Err(e) => return Err(e.to_string()),
        }
    };
    let mut w = BufWriter::new(file);
    write_results(&mut w, data, d)
        .and_then(|_| w.flush())
        .map_err(|e| format!("無法完整寫入 {}。{e}", path.display()))?;
    Ok(path)
}
