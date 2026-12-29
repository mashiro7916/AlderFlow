//! Filter values are stable IDs in saved searches. Append new choices at the
//! end of a group. The zero value always means no constraint.
use super::*;

struct Group {
    title: &'static str,
    // Name shown on the chip and the corresponding normal-mode query.
    choices: &'static [(&'static str, &'static str)],
}

const GROUPS: [Group; 7] = [
    Group {
        title: "類型",
        choices: &[
            ("圖片", "type:image"),
            ("影片", "type:video"),
            ("文件", "type:document"),
            ("音樂", "type:audio"),
            ("壓縮檔", "type:archive"),
            ("程式與開發", "type:code"),
            ("資料夾", "type:folder"),
            ("所有檔案", "type:file"),
        ],
    },
    Group {
        title: "檔案大小",
        choices: &[
            ("小於 1 MB", "size:<1MB"),
            ("1 MB 以上", "size:>=1MB"),
            ("100 MB 以上", "size:>=100MB"),
            ("大於 1 GB", "size:>1GB"),
            ("10 GB 以上", "size:>=10GB"),
        ],
    },
    Group {
        title: "修改時間",
        choices: &[
            ("近 24 小時", "modified:1d"),
            ("近 7 天", "modified:7d"),
            ("近 30 天", "modified:30d"),
            ("90 天未修改", "older:90d"),
            ("一年未修改", "older:365d"),
        ],
    },
    Group {
        title: "空白項目",
        choices: &[("只看空白項目", "empty:"), ("排除空白項目", "NOT empty:")],
    },
    Group {
        title: "解析度",
        choices: &[
            ("長邊 ≥ 1280 px", "(width:>=1280 OR height:>=1280)"),
            ("長邊 ≥ 1920 px", "(width:>=1920 OR height:>=1920)"),
            ("長邊 ≥ 2560 px", "(width:>=2560 OR height:>=2560)"),
            ("長邊 ≥ 3840 px", "(width:>=3840 OR height:>=3840)"),
        ],
    },
    Group {
        title: "影片長度",
        choices: &[
            ("短於 1 分鐘", "duration:<1m"),
            ("1 至未滿 10 分鐘", "duration:>=1m duration:<10m"),
            ("10 分鐘以上", "duration:>=10m"),
            ("30 分鐘以上", "duration:>=30m"),
            ("1 小時以上", "duration:>=1h"),
        ],
    },
    Group {
        title: "編碼",
        choices: &[
            ("H.264", "codec:H264"),
            ("H.265", "codec:HEVC"),
            ("AV1", "codec:AV1"),
            ("VP9", "codec:VP9"),
            ("MJPEG", "codec:MJPEG"),
            ("JPEG", "codec:JPEG"),
            ("PNG", "codec:PNG"),
        ],
    },
];

fn filter_label(key: &'static str) -> &'static str {
    match key {
        "類型" => crate::tr!("類型", "種類", "Type"),
        "資料夾" => crate::tr!("資料夾", "フォルダー", "Folders"),
        "所有檔案" => crate::tr!("所有檔案", "すべてのファイル", "All files"),
        "檔案大小" => crate::tr!("檔案大小", "サイズ", "Size"),
        "小於 1 MB" => crate::tr!("小於 1 MB", "1 MB 未満", "Under 1 MB"),
        "1 MB 以上" => crate::tr!("1 MB 以上", "1 MB 以上", "1 MB or more"),
        "100 MB 以上" => crate::tr!("100 MB 以上", "100 MB 以上", "100 MB or more"),
        "大於 1 GB" => crate::tr!("大於 1 GB", "1 GB 超", "Over 1 GB"),
        "10 GB 以上" => crate::tr!("10 GB 以上", "10 GB 以上", "10 GB or more"),
        "修改時間" => crate::tr!("修改時間", "更新日時", "Modified"),
        "近 24 小時" => crate::tr!("近 24 小時", "過去 24 時間", "Last 24 hours"),
        "近 7 天" => crate::tr!("近 7 天", "過去 7 日間", "Last 7 days"),
        "近 30 天" => crate::tr!("近 30 天", "過去 30 日間", "Last 30 days"),
        "90 天未修改" => crate::tr!("90 天未修改", "90 日間更新なし", "Unchanged for 90 days"),
        "一年未修改" => crate::tr!("一年未修改", "1 年間更新なし", "Unchanged for a year"),
        "空白項目" => crate::tr!("空白項目", "空の項目", "Empty items"),
        "只看空白項目" => crate::tr!("只看空白項目", "空の項目のみ", "Empty only"),
        "排除空白項目" => crate::tr!("排除空白項目", "空の項目を除外", "Exclude empty"),
        "解析度" => crate::tr!("解析度", "解像度", "Resolution"),
        "長邊 ≥ 1280 px" => crate::tr!("長邊 ≥ 1280 px", "長辺 ≥ 1280 px", "Long side ≥ 1280 px"),
        "長邊 ≥ 1920 px" => crate::tr!("長邊 ≥ 1920 px", "長辺 ≥ 1920 px", "Long side ≥ 1920 px"),
        "長邊 ≥ 2560 px" => crate::tr!("長邊 ≥ 2560 px", "長辺 ≥ 2560 px", "Long side ≥ 2560 px"),
        "長邊 ≥ 3840 px" => crate::tr!("長邊 ≥ 3840 px", "長辺 ≥ 3840 px", "Long side ≥ 3840 px"),
        "影片長度" => crate::tr!("影片長度", "再生時間", "Duration"),
        "短於 1 分鐘" => crate::tr!("短於 1 分鐘", "1 分未満", "Under 1 min"),
        "1 至未滿 10 分鐘" => crate::tr!("1 至未滿 10 分鐘", "1 分以上 10 分未満", "1 to under 10 min"),
        "10 分鐘以上" => crate::tr!("10 分鐘以上", "10 分以上", "10 min or more"),
        "30 分鐘以上" => crate::tr!("30 分鐘以上", "30 分以上", "30 min or more"),
        "1 小時以上" => crate::tr!("1 小時以上", "1 時間以上", "1 hour or more"),
        "編碼" => crate::tr!("編碼", "コーデック", "Codec"),
        "不限" => crate::tr!("不限", "指定なし", "Any"),
        _ => super::space_home::category_label(key),
    }
}

fn active(filters: &[u8; 7]) -> impl Iterator<Item = (usize, &'static str, &'static str)> + '_ {
    filters.iter().enumerate().filter_map(|(i, value)| {
        let choice = usize::from(*value).checked_sub(1)?;
        GROUPS[i]
            .choices
            .get(choice)
            .map(|&(label, term)| (i, label, term))
    })
}

pub(crate) fn filter_query(filters: &[u8; 7]) -> String {
    active(filters)
        .map(|(_, _, term)| term)
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn labels(filters: &[u8; 7]) -> Vec<(usize, &'static str)> {
    active(filters).map(|(i, label, _)| (i, filter_label(label))).collect()
}

impl Browser {
    pub(super) fn search_filters(&self, width: f32, cx: &Cx) -> Div {
        let filters = self.space.find.filters;
        let narrow = width < 480.;
        let mut content = div()
            .id("search-filter-panel")
            .w_full()
            .h_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px(px(if narrow { 8. } else { 12. }))
            .py(px(8.))
            .gap_2()
            .text_size(px(13.))
            .text_color(rgb(INK));
        for (i, group) in GROUPS.iter().enumerate() {
            if i == 4 {
                content = content.child(
                    div()
                        .flex_shrink_0()
                        .w_full()
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .pt(px(8.))
                        .pb(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child(crate::tr!("媒體條件需讀取檔案屬性，首次搜尋可能較久。", "メディアの条件ではファイルの属性を読み取るため、初回の検索に時間がかかる場合があります。", "Media filters read file properties. The first search may take longer.")),
                        ),
                );
            }
            let mut options = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .min_w_0()
                .gap_1()
                .when(!narrow, |d| d.flex_1())
                .when(narrow, |d| d.w_full());
            for (j, &(label, _)) in std::iter::once(&("不限", ""))
                .chain(group.choices.iter())
                .enumerate()
            {
                let label = filter_label(label);
                let chosen = filters[i] as usize == j;
                let selected = chosen && j != 0;
                let next = if chosen { 0 } else { j as u8 };
                let tooltip = if selected {
                    crate::tf!("取消「{label}」", "「{label}」を解除", "Clear “{label}”")
                } else if j == 0 {
                    crate::tf!("不限制{}", "{}を指定しない", "No limit on {}", filter_label(group.title))
                } else {
                    format!("{} · {label}", filter_label(group.title))
                };
                let chip = line()
                    .id(("search-filter", i * 256 + j))
                    .h(px(28.))
                    .px(px(8.))
                    .gap_1()
                    .flex_shrink_0()
                    .rounded_md()
                    .cursor_pointer()
                    .justify_center()
                    .when(selected, |d| d.bg(rgb(MINT)))
                    .text_color(rgb(if chosen {
                        TEAL
                    } else if j == 0 {
                        MUTED
                    } else {
                        SECONDARY
                    }))
                    .when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(INK)))
                    .tooltip(tip(tooltip))
                    .child(label)
                    .when(selected, |d| d.child(icon("\u{e711}", TEAL, 10.)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.space.find.filters[i] == next {
                            return;
                        }
                        this.space.find.filters[i] = next;
                        this.space_search(cx);
                        cx.notify();
                    }));
                options = options.child(chip);
            }
            let row = div()
                .flex()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .gap(px(if narrow { 4. } else { 8. }))
                .when(narrow, |d| d.flex_col())
                .when(!narrow, |d| d.flex_row())
                .child(
                    div()
                        .w(px(72.))
                        .flex_shrink_0()
                        .text_color(rgb(SECONDARY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(!narrow, |d| d.pt(px(4.)))
                        .child(filter_label(group.title)),
                )
                .child(options);
            content = content.child(row);
        }
        div()
            .w_full()
            .min_w_0()
            .h(px(230.))
            .min_h(px(105.))
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SUBTLE))
            .child(content)
    }
}
