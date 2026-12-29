use super::*;

impl Browser {
    pub(super) fn preview(&mut self, e: &Entry, cx: &mut Cx) {
        let ext = e
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let p = e.path.clone();
        let file = p.clone();
        if e.dir {
            self.detail = Some(Preview::Info(crate::tr!("資料夾", "フォルダー", "Folder").into()));
            return;
        }
        if let Some(index) = self
            .tab()
            .archive
            .clone()
            .filter(|_| !self.space.return_preview)
        {
            self.archive_preview(index, e, cx);
            return;
        }
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp"
        ) && e.size <= 24 * 1024 * 1024
        {
            self.detail = Some(Preview::Picture(file));
            return;
        }
        let task = cx.background_spawn(async move {
            use std::io::Read;
            if !matches!(
                ext.as_str(),
                "txt"
                    | "rs"
                    | "c"
                    | "h"
                    | "py"
                    | "js"
                    | "ts"
                    | "jsx"
                    | "css"
                    | "cpp"
                    | "cs"
                    | "go"
                    | "java"
                    | "vue"
                    | "html"
                    | "md"
                    | "mdx"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "log"
                    | "tsv"
                    | "csv"
                    | "xml"
                    | "ini"
                    | "bat"
                    | "ps1"
                    | "sh"
                    | "sql"
                    | "cfg"
                    | "gitignore"
                    | "srt"
                    | ""
            ) {
                return Preview::Info(crate::tr!(
                    "此格式請使用預設應用程式開啟",
                    "この形式は既定のアプリで開いてください",
                    "Open this file type with the default app"
                ).into());
            }
            let mut b = vec![];
            if let Err(err) = fs::File::open(file).and_then(|f| f.take(65536).read_to_end(&mut b)) {
                return Preview::Info(err.to_string());
            }
            if b.contains(&0) {
                return Preview::Info(crate::tr!(
                    "無法以純文字預覽此檔案",
                    "このファイルをテキストとしてプレビューできません",
                    "Can’t preview this file as plain text"
                ).into());
            }
            let mut s = String::from_utf8_lossy(&b).into_owned();
            if s.is_empty() {
                s.push_str(crate::tr!("（空白檔案）", "（空のファイル）", "(Empty file)"))
            }
            if b.len() == 65536 {
                s.push_str(crate::tr!("\n… 僅顯示前 64 KB", "\n… 最初の 64 KB のみ表示", "\n… Showing only the first 64 KB"))
            }
            Preview::Text(s)
        });
        cx.spawn(async move |this, cx| {
            let detail = task.await;
            let _ = this.update(cx, |this, cx| {
                if matches!(&this.dialog,Some(Modal::Preview(item)) if item.path==p) {
                    this.detail = Some(detail);
                    cx.notify()
                }
            });
        })
        .detach();
    }
}
