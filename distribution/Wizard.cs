using System;
using System.Drawing;
using System.IO;
using System.Windows.Forms;

internal sealed class Wizard : Form
{
    private static readonly Color Accent = Color.FromArgb(34, 86, 188);
    private static readonly Color Ink = Color.FromArgb(24, 38, 58);
    private static readonly Color Muted = Color.FromArgb(82, 98, 121);
    private static readonly Color Line = Color.FromArgb(216, 224, 235);
    private static readonly Color Soft = Color.FromArgb(242, 245, 250);
    private static readonly Color Selected = Color.FromArgb(226, 237, 255);
    private static readonly Color ErrorText = Color.FromArgb(174, 42, 48);

    private readonly bool updating;
    private readonly float scale;
    private readonly TextBox location;
    private readonly Button browse;
    private readonly CheckBox desktop;
    private readonly CheckBox start;
    private readonly CheckBox launch;
    private readonly Panel[] pages = new Panel[3];
    private readonly Panel[] progress = new Panel[3];
    private readonly RadioButton[] presets = new RadioButton[4];
    private readonly Label[] presetHelp = new Label[4];
    private readonly Panel[] presetRows = new Panel[4];
    private readonly CheckBox[] switches = new CheckBox[7];
    private readonly Label pageTitle;
    private readonly Label stepCount;
    private readonly Label stageLabel;
    private readonly Label activeMode;
    private readonly Button next;
    private readonly Button previous;
    private readonly Button cancel;
    private int step;
    private int preset;
    private bool changing;
    private string savedCustom;

    // --setup-apply: reserved (0), folders, drives, context, hotkey, startup, redirect, select.
    internal const string Independent = "00000001";
    private static readonly string[] Codes = { Independent, "00011101", "01111111" };
    private static readonly string[] Names = { "獨立使用", "加強整合", "完整整合", "自訂設定" };
    private static readonly string[] Steps = { "安裝位置與捷徑", "選擇 Windows 整合模式", "確認整合選項" };
    private static readonly string[] Overview = {
        "自行開啟 AlderFlow。資料夾、磁碟機和 Win + E 仍由 Windows 處理，不新增右鍵選單或登入常駐。",
        "用右鍵選單或 Win + E 開啟 AlderFlow，登入後常駐系統匣。按兩下資料夾或磁碟機仍會開啟檔案總管。",
        "包含加強整合。按兩下資料夾或磁碟機也會開啟 AlderFlow，並嘗試接手新開的檔案總管視窗。",
        "逐項選擇要啟用的功能。第一次選擇時會沿用剛才的模式。"
    };
    private static readonly string[] Titles = {
        "用 AlderFlow 開啟資料夾",
        "用 AlderFlow 開啟磁碟機",
        "在右鍵選單加入「使用 AlderFlow 開啟」",
        "按 Win + E 開啟 AlderFlow",
        "登入 Windows 時在背景啟動",
        "接手新開的檔案總管視窗",
        "開啟檔案位置時自動選取檔案"
    };
    private static readonly string[] Details = {
        "在桌面或檔案總管按兩下一般資料夾時，由 AlderFlow 開啟。",
        "在「本機」按兩下磁碟機時，直接瀏覽該磁碟的根目錄。",
        "按右鍵開啟資料夾或定位檔案。Windows 11 第一層選單需管理員核准，讓本機信任套件專用憑證。",
        "這組快捷鍵只在 AlderFlow 執行時生效。從系統匣結束程式後，會恢復原本的行為。",
        "登入後常駐系統匣，讓快捷鍵及視窗轉交立即可用，不會開啟主視窗。",
        "例如從 Chrome 開啟下載位置。檔案總管可能短暫出現，若沿用舊視窗，可能無法轉交。",
        "其他程式傳入檔案位置時，反白該檔案。關閉後只顯示所在資料夾。"
    };

    public string Destination { get { return location.Text.Trim(); } }
    public bool DesktopLink { get { return desktop.Checked; } }
    public bool StartLink { get { return start.Checked; } }
    public bool Launch { get { return launch.Checked; } }
    public string IntegrationCode {
        get {
            string value = "0";
            foreach (CheckBox option in switches) value += option.Checked ? "1" : "0";
            return value;
        }
    }

    public Wizard(string destination, bool existing, string initial, bool desktopChecked, bool startChecked)
    {
        SuspendLayout();
        updating = existing;
        AutoScaleMode = AutoScaleMode.None;
        using (Graphics g = Graphics.FromHwnd(IntPtr.Zero)) scale = g.DpiX / 96f;
        Font = new Font("Microsoft JhengHei UI", 10F, FontStyle.Regular, GraphicsUnit.Point);
        BackColor = Color.White;
        ForeColor = Ink;
        Text = existing ? "更新 AlderFlow" : "安裝 AlderFlow";
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        MinimizeBox = false;
        Icon appIcon = System.Drawing.Icon.ExtractAssociatedIcon(Application.ExecutablePath);
        if (appIcon != null) Icon = appIcon;
        location = new TextBox {
            Font = Font, Text = destination, ReadOnly = existing, AccessibleName = "安裝位置",
            BorderStyle = BorderStyle.FixedSingle, ForeColor = Ink, TabIndex = 0,
            BackColor = existing ? Soft : Color.White
        };
        if (!existing) {
            browse = ActionButton("瀏覽…", false);
            browse.TabIndex = 1;
            browse.Click += Browse;
        }
        desktop = Option("建立桌面捷徑", desktopChecked, 2);
        start = Option("加入開始功能表", startChecked, 3);
        launch = Option((existing ? "更新" : "安裝") + "完成後開啟 AlderFlow", true, 4);
        pageTitle = Caption("", 15F, FontStyle.Bold, Ink);
        stepCount = Caption("", 10F, FontStyle.Bold, Accent);
        stageLabel = Caption("", 9.5F, FontStyle.Regular, Muted);
        activeMode = Caption("", 10F, FontStyle.Bold, Accent);
        next = ActionButton("下一步", true);
        previous = ActionButton("上一步", false);
        cancel = ActionButton("取消", false);
        cancel.DialogResult = DialogResult.Cancel;
        previous.Click += delegate { if (step > 0) ShowPage(step - 1); };
        next.Click += delegate {
            if (step == 0 && String.IsNullOrWhiteSpace(Destination)) {
                location.Focus();
                return;
            }
            if (step < 2) { ShowPage(step + 1); return; }
            DialogResult = DialogResult.OK;
        };
        AcceptButton = next;
        CancelButton = cancel;
        for (int i = 0; i < switches.Length; ++i) {
            switches[i] = Option(Titles[i], false, i);
            switches[i].AccessibleDescription = Details[i];
            switches[i].CheckedChanged += Edit;
        }

        // Keep progress and navigation outside the scrollable page at every DPI.
        Rectangle work = Screen.FromPoint(System.Windows.Forms.Cursor.Position).WorkingArea;
        Size frame = SizeFromClientSize(Size.Empty);
        int width = Math.Min(Dp(696), work.Width - frame.Width - Dp(16));
        Panel header = Header(width, appIcon);
        Panel footer = Footer(width);
        int available = work.Height - frame.Height - Dp(16) - header.Height - footer.Height;
        int bodyWidth = width - SystemInformation.VerticalScrollBarWidth - Dp(2);
        var bodies = new Panel[] { General(bodyWidth), Modes(bodyWidth), Options(bodyWidth) };
        int tallest = Math.Max(bodies[0].Height, bodies[1].Height);
        int height = Math.Max(1, Math.Min(available, Math.Min(Dp(524), tallest)));
        ClientSize = new Size(width, header.Height + height + footer.Height);
        header.Location = Point.Empty;
        footer.Top = ClientSize.Height - footer.Height;
        Controls.Add(header);
        for (int i = 0; i < pages.Length; ++i) {
            Panel viewport = pages[i] = new Panel {
                AutoScroll = true, Visible = false, TabIndex = 0, AccessibleName = Steps[i]
            };
            viewport.SetBounds(0, header.Height, width, height);
            if (bodies[i].Height <= height) bodies[i].Left = (width - bodyWidth) / 2;
            viewport.Controls.Add(bodies[i]);
            viewport.AutoScrollMinSize = new Size(0, bodies[i].Height);
            Controls.Add(viewport);
        }
        Controls.Add(footer);
        preset = Array.IndexOf(Codes, initial);
        if (preset < 0) { preset = 3; savedCustom = initial; }
        ApplyCode(initial);
        ShowPage(0);
        ResumeLayout(true);
    }

    private void ShowPage(int index)
    {
        step = index;
        for (int n = 0; n < pages.Length; ++n) {
            pages[n].Visible = n == step;
            progress[n].BackColor = n <= step ? Accent : Line;
        }
        pages[step].AutoScrollPosition = Point.Empty;
        pageTitle.Text = Steps[step];
        stepCount.Text = "步驟 " + (step + 1) + " / 3";
        previous.Visible = step > 0;
        cancel.Left = (step == 0 ? next.Left : previous.Left) - cancel.Width - Dp(8);
        next.Text = step == 2 ? (updating ? "更新" : "安裝") : step == 1 ? "確認選項" : "下一步";
        SetSummary();
        if (Visible) {
            if (step == 0) location.Focus();
            else if (step == 1) presets[preset].Focus();
            else switches[0].Focus();
            if (step != 1) pages[step].AutoScrollPosition = Point.Empty;
        }
    }

    internal void ReturnAfterError(bool integration)
    {
        DialogResult = DialogResult.None;
        ShowPage(integration ? 1 : 0);
    }

    private void SetSummary()
    {
        stageLabel.Text = step == 0 ? (updating ? "更新現有版本" : "僅安裝給目前帳戶") : Names[preset];
        activeMode.Text = preset == 3 ? "自訂設定　勾選要啟用的功能" :
            Names[preset] + "　修改選項後會切換為自訂設定";
        for (int i = 0; i < presets.Length; ++i) {
            bool selected = i == preset;
            Color fill = selected ? Selected : Color.White;
            presets[i].ForeColor = selected ? Accent : Ink;
            presetHelp[i].ForeColor = selected ? Ink : Muted;
            presets[i].BackColor = presetHelp[i].BackColor = presetRows[i].BackColor = fill;
        }
    }

    private void ApplyCode(string code)
    {
        changing = true;
        try {
            for (int i = 0; i < switches.Length; ++i) switches[i].Checked = code[i + 1] == '1';
            presets[preset].Checked = true;
        } finally { changing = false; }
        SetSummary();
    }

    private void Edit(object sender, EventArgs e)
    {
        if (changing) return;
        savedCustom = IntegrationCode;
        preset = 3;
        changing = true;
        try { presets[3].Checked = true; } finally { changing = false; }
        SetSummary();
    }

    private void PickMode(object sender, EventArgs e)
    {
        RadioButton radio = (RadioButton)sender;
        if (changing || !radio.Checked) return;
        preset = (int)radio.Tag;
        if (preset == 3 && savedCustom == null) savedCustom = IntegrationCode;
        ApplyCode(preset == 3 ? savedCustom : Codes[preset]);
    }

    private int Dp(int n) { return (int)Math.Round(n * scale); }

    private int HeightOf(string text, Font font, int width)
    {
        Size measured = TextRenderer.MeasureText(text, font, new Size(Math.Max(1, width - Dp(2)), Int32.MaxValue),
            TextFormatFlags.WordBreak | TextFormatFlags.NoPrefix | TextFormatFlags.TextBoxControl);
        return Math.Max(font.Height, measured.Height) + Dp(4);
    }

    private int AddLabel(Panel body, Label label, int x, int y, int width)
    {
        label.SetBounds(x, y, width, HeightOf(label.Text, label.Font, width));
        body.Controls.Add(label);
        return label.Bottom;
    }

    private int Hint(Panel body, string text, int x, int y, int width)
    {
        return AddLabel(body, Caption(text, 9.5F, FontStyle.Regular, Muted), x, y, width);
    }

    private int Tip(Panel body, string text, int x, int y, int width)
    {
        int px = Dp(12), py = Dp(12);
        var tip = new Panel { BackColor = Soft };
        var label = Caption(text, 9.5F, FontStyle.Regular, Ink);
        int end = AddLabel(tip, label, px, py, width - 2 * px);
        tip.SetBounds(x, y, width, end + py);
        body.Controls.Add(tip);
        return tip.Bottom;
    }

    private int Rule(Panel body, int x, int y, int width)
    {
        var rule = new Panel { BackColor = Line };
        rule.SetBounds(x, y, width, Math.Max(1, Dp(1)));
        body.Controls.Add(rule);
        return rule.Bottom;
    }

    private int OptionRow(Panel body, ButtonBase item, int x, int y, int width)
    {
        int checkWidth = Math.Max(Dp(24), SystemInformation.MenuCheckSize.Width + Dp(12));
        int textHeight = HeightOf(item.Text, item.Font, width - checkWidth);
        int actual = Math.Max(item.GetPreferredSize(Size.Empty).Height, textHeight);
        item.SetBounds(x, y, width, Math.Max(Dp(28), actual + Dp(4)));
        body.Controls.Add(item);
        return item.Bottom;
    }

    private int Setting(Panel body, CheckBox option, string detail, int x, int y, int width)
    {
        y = OptionRow(body, option, x, y, width);
        option.AccessibleDescription = detail;
        var note = Caption(detail, 9.5F, FontStyle.Regular, Muted);
        note.Cursor = Cursors.Hand;
        note.Click += delegate { option.Focus(); option.Checked = !option.Checked; };
        return AddLabel(body, note, x + Dp(24), y, width - Dp(24));
    }

    private Panel General(int width)
    {
        var body = new Panel { Font = Font };
        int pad = Dp(24), inner = width - 2 * pad;
        int y = AddLabel(body, Section(updating ? "目前安裝位置" : "安裝資料夾"), pad, Dp(20), inner) + Dp(8);
        int rowHeight = Math.Max(Dp(36), Math.Max(location.PreferredHeight + Dp(8), Font.Height + Dp(16)));
        int fieldWidth = inner;
        if (browse != null) {
            int bw = Math.Max(Dp(88), TextRenderer.MeasureText(browse.Text, browse.Font).Width + Dp(24));
            browse.SetBounds(width - pad - bw, y, bw, rowHeight);
            fieldWidth -= bw + Dp(8);
            body.Controls.Add(browse);
        }
        location.SetBounds(pad, y + (rowHeight - location.PreferredHeight) / 2, fieldWidth, location.PreferredHeight);
        body.Controls.Add(location);
        string guidance = updating ? "更新時沿用此位置，保留個人設定、操作紀錄與索引。" :
            "按「瀏覽」選擇上層資料夾，安裝程式會自動加上 AlderFlow 子資料夾。";
        var pathHint = Caption(guidance, 9.5F, FontStyle.Regular, Muted);
        y = AddLabel(body, pathHint, pad, y + rowHeight + Dp(8), inner);
        location.AccessibleDescription = guidance;
        location.TextChanged += delegate {
            bool empty = String.IsNullOrWhiteSpace(Destination);
            next.Enabled = !empty;
            next.BackColor = empty ? Line : Accent;
            pathHint.ForeColor = empty ? ErrorText : Muted;
            pathHint.Text = empty ? "請輸入安裝位置，或按「瀏覽」選擇資料夾。" : guidance;
            location.AccessibleDescription = pathHint.Text;
        };
        y = Rule(body, pad, y + Dp(16), inner);
        y = AddLabel(body, Section("捷徑"), pad, y + Dp(16), inner);
        y = Setting(body, desktop, "在桌面按兩下捷徑即可開啟 AlderFlow。", pad, y + Dp(8), inner);
        y = Setting(body, start, "從「開始」搜尋 AlderFlow，或在應用程式清單中找到它。", pad, y + Dp(8), inner);
        y = Rule(body, pad, y + Dp(16), inner);
        y = Setting(body, launch, "只影響這次是否開啟主視窗。登入時是否常駐可在下一步設定。", pad, y + Dp(12), inner);
        y = Tip(body, updating ? "下一步可調整 Windows 整合。按下「更新」後，變更才會生效。" :
            "下一步可選擇 Windows 整合模式。預設為「獨立使用」，按下「安裝」後才會套用設定。",
            pad, y + Dp(20), inner);
        body.Size = new Size(width, y + Dp(20));
        return body;
    }

    private Panel Modes(int width)
    {
        var body = new Panel { Font = Font };
        int pad = Dp(24), inner = width - 2 * pad, inset = Dp(12), indent = Dp(24);
        int y = Hint(body, "選擇要交給 AlderFlow 的操作。下一步仍可逐項調整。", pad, Dp(16), inner) + Dp(12);
        for (int i = 0; i < Names.Length; ++i) {
            int index = i, top = y;
            var radio = presets[i] = new RadioButton {
                Text = Names[i], Tag = i, TabIndex = i, AutoSize = false, UseVisualStyleBackColor = false,
                Cursor = Cursors.Hand, Font = new Font(Font, FontStyle.Bold), AccessibleDescription = Overview[i]
            };
            radio.CheckedChanged += PickMode;
            y = OptionRow(body, radio, pad + inset, y + Dp(8), inner - 2 * inset);
            var hint = presetHelp[i] = Caption(Overview[i], 9.5F, FontStyle.Regular, Muted);
            hint.Cursor = Cursors.Hand;
            y = AddLabel(body, hint, pad + inset + indent, y, inner - 2 * inset - indent) + Dp(12);

            // Keep all radios in the same parent so arrow-key navigation stays native.
            var row = presetRows[i] = new Panel { Cursor = Cursors.Hand, TabStop = false };
            row.SetBounds(pad, top, inner, y - top);
            EventHandler select = delegate { presets[index].Checked = true; presets[index].Focus(); };
            row.Click += select;
            hint.Click += select;
            body.Controls.Add(row);
            row.SendToBack();
            if (i < Names.Length - 1) y = Rule(body, pad, y, inner);
        }
        y = Tip(body, "Windows 11 第一層右鍵選單需管理員核准專用憑證。日後可在 AlderFlow 的「Windows 整合」調整或還原設定。",
            pad, y + Dp(16), inner);
        body.Size = new Size(width, y + Dp(16));
        return body;
    }

    private Panel Options(int width)
    {
        var body = new Panel { Font = Font };
        int pad = Dp(24), inner = width - 2 * pad;
        activeMode.Text = "自訂設定　修改選項後會切換為自訂設定";
        int y = AddLabel(body, activeMode, pad, Dp(16), inner);
        string[] groups = { "開啟資料夾與右鍵選單", "快捷鍵與背景執行", "從其他程式開啟" };
        for (int i = 0; i < switches.Length; ++i) {
            if (i % 3 == 0) {
                if (i != 0) y = Rule(body, pad, y + Dp(16), inner);
                y = AddLabel(body, Section(groups[i / 3]), pad, y + Dp(12), inner);
            }
            y = Setting(body, switches[i], Details[i], pad, y + Dp(8), inner);
            if (i == 5) {
                y = Tip(body, "Win + E 和視窗轉交需要背景常駐。啟用任一項後，即使不開啟主視窗，AlderFlow 也會在安裝完成時啟動。可從系統匣結束程式。",
                    pad, y + Dp(12), inner);
            }
        }
        y = Hint(body, "在新分頁開啟。若相同路徑已開啟，會切回原分頁。", pad, y + Dp(8), inner);
        body.Size = new Size(width, y + Dp(20));
        return body;
    }

    private Panel Header(int width, Icon appIcon)
    {
        var head = new Panel { BackColor = Soft, TabStop = false };
        int pad = Dp(24), size = Dp(36), left = pad;
        if (appIcon != null && width >= Dp(480)) left += size + Dp(12);
        int countWidth = TextRenderer.MeasureText("步驟 3 / 3", stepCount.Font).Width + Dp(8);
        int titleWidth = width - left - pad - countWidth - Dp(12);
        int height = Math.Max(size, stepCount.Font.Height + Dp(8));
        foreach (string title in Steps)
            height = Math.Max(height, HeightOf(title, pageTitle.Font, titleWidth));
        pageTitle.SetBounds(left, Dp(16), titleWidth, height);
        stepCount.TextAlign = ContentAlignment.MiddleRight;
        stepCount.SetBounds(width - pad - countWidth, Dp(16), countWidth, height);
        head.Controls.AddRange(new Control[] { pageTitle, stepCount });
        if (left > pad) {
            var logo = new PictureBox { SizeMode = PictureBoxSizeMode.Zoom, Image = appIcon.ToBitmap() };
            logo.SetBounds(pad, Dp(16) + (height - size) / 2, size, size);
            head.Controls.Add(logo);
        }

        int y = height + Dp(32), gap = Dp(4), thickness = Math.Max(2, Dp(3));
        int track = width - 2 * gap;
        for (int i = 0; i < progress.Length; ++i) {
            Panel segment = progress[i] = new Panel { TabStop = false };
            segment.SetBounds(track * i / 3 + gap * i, y, track * (i + 1) / 3 - track * i / 3, thickness);
            head.Controls.Add(segment);
        }
        head.Size = new Size(width, y + thickness);
        return head;
    }

    private Panel Footer(int width)
    {
        var footer = new Panel { BackColor = Soft, TabIndex = 1 };
        int pad = Dp(24), gap = Dp(8), top = Dp(12);
        int height = Math.Max(Dp(36), Font.Height + Dp(16));
        int maxButton = (width - 2 * pad - 2 * gap) / 3;
        int button = Math.Min(maxButton, Math.Max(Dp(96), TextRenderer.MeasureText("確認選項", next.Font).Width + Dp(24)));
        footer.Size = new Size(width, height + top * 2);
        Rule(footer, 0, 0, width);
        next.SetBounds(width - pad - button, top, button, height);
        previous.SetBounds(next.Left - button - gap, top, button, height);
        cancel.SetBounds(previous.Left - button - gap, top, button, height);
        previous.TabIndex = 0;
        next.TabIndex = 1;
        cancel.TabIndex = 2;
        footer.Controls.AddRange(new Control[] { previous, next, cancel });
        int room = cancel.Left - pad - gap;
        if (room >= TextRenderer.MeasureText("僅安裝給目前帳戶", stageLabel.Font).Width + Dp(8)) {
            stageLabel.SetBounds(pad, top, room, height);
            footer.Controls.Add(stageLabel);
        }
        return footer;
    }

    private void Browse(object sender, EventArgs args)
    {
        using (FolderBrowserDialog picker = new FolderBrowserDialog())
        {
            picker.Description = "選擇安裝位置的上層資料夾";
            picker.ShowNewFolderButton = true;
            if (picker.ShowDialog(this) != DialogResult.OK) return;
            string parent = picker.SelectedPath;
            location.Text = string.Equals(Path.GetFileName(parent.TrimEnd('\\', '/')),
                "AlderFlow", StringComparison.OrdinalIgnoreCase) ?
                parent : Path.Combine(parent, "AlderFlow");
            location.SelectionStart = location.TextLength;
            location.ScrollToCaret();
        }
    }

    private static Label Caption(string text, float size, FontStyle style, Color color)
    {
        return new Label {
            Font = new Font("Microsoft JhengHei UI", size, style, GraphicsUnit.Point),
            ForeColor = color, Text = text, UseMnemonic = false,
            TextAlign = ContentAlignment.MiddleLeft, Margin = Padding.Empty
        };
    }

    private static Label Section(string text)
    {
        return Caption(text, 10.5F, FontStyle.Bold, Ink);
    }

    private CheckBox Option(string text, bool selected, int tab)
    {
        return new CheckBox {
            Text = text, Checked = selected, TabIndex = tab, Font = Font, AutoSize = false,
            UseMnemonic = false, Margin = Padding.Empty, Cursor = Cursors.Hand
        };
    }

    private Button ActionButton(string text, bool primary)
    {
        Button button = new Button();
        button.Text = text;
        button.Font = primary ? new Font(Font, FontStyle.Bold) : Font;
        button.AutoSize = false;
        button.TextAlign = ContentAlignment.MiddleCenter;
        button.Margin = Padding.Empty;
        button.UseVisualStyleBackColor = false;
        button.FlatStyle = FlatStyle.Flat;
        button.BackColor = primary ? Accent : Color.White;
        button.ForeColor = primary ? Color.White : Ink;
        button.FlatAppearance.BorderSize = primary ? 0 : 1;
        button.FlatAppearance.BorderColor = Line;
        button.FlatAppearance.MouseOverBackColor = primary ? Color.FromArgb(25, 70, 158) : Selected;
        button.FlatAppearance.MouseDownBackColor = primary ? Color.FromArgb(20, 57, 126) : Line;
        button.Cursor = Cursors.Hand;
        return button;
    }
}
