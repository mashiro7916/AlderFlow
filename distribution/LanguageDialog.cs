using System;
using System.Drawing;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

internal static partial class Setup
{
    [DllImport("kernel32.dll")] static extern ushort SetThreadUILanguage(ushort languageId);

    // Keep each name in its own language even when Windows uses a different one.
    static bool ChooseLanguage()
    {
        using (var font = new Font("Segoe UI", 10F))
        using (var titleFont = new Font(font.FontFamily, 14F, FontStyle.Bold))
        using (var icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath))
        using (var form = new Form {
            AutoScaleMode = AutoScaleMode.None, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink,
            StartPosition = FormStartPosition.CenterScreen, FormBorderStyle = FormBorderStyle.FixedDialog,
            BackColor = Color.White, ForeColor = Color.FromArgb(24, 38, 58), Font = font, Icon = icon,
            MaximizeBox = false, MinimizeBox = false
        }) {
            float scale;
            using (var g = form.CreateGraphics()) scale = g.DpiX / 96F;
            Func<int, int> dp = n => (int)Math.Ceiling(n * scale);
            var layout = new TableLayoutPanel {
                ColumnCount = 1, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink,
                MinimumSize = new Size(dp(368), 0), Margin = Padding.Empty, Padding = new Padding(dp(22))
            };
            var title = new Label { AutoSize = true, Font = titleFont, Margin = new Padding(0, 0, 0, dp(12)) };
            layout.Controls.Add(title);
            var buttons = new FlowLayoutPanel {
                AutoSize = true, WrapContents = false, Anchor = AnchorStyles.Right,
                Margin = new Padding(0, dp(20), 0, 0)
            };
            var cancel = new Button {
                AutoSize = true, MinimumSize = new Size(dp(92), dp(34)), UseVisualStyleBackColor = true,
                Margin = new Padding(0, 0, dp(8), 0), DialogResult = DialogResult.Cancel
            };
            var next = new Button {
                AutoSize = true, MinimumSize = cancel.MinimumSize, FlatStyle = FlatStyle.Flat,
                BackColor = Color.FromArgb(34, 86, 188), ForeColor = Color.White,
                Margin = Padding.Empty, DialogResult = DialogResult.OK
            };
            next.FlatAppearance.BorderSize = 0;
            buttons.Controls.Add(cancel);
            buttons.Controls.Add(next);
            Action localize = () => {
                form.Text = L("安裝 AlderFlow", "AlderFlow のセットアップ", "AlderFlow Setup");
                title.Text = L("選擇安裝語言", "インストール言語の選択", "Choose a setup language");
                cancel.Text = L("取消", "キャンセル", "Cancel");
                next.Text = L("下一步", "次へ", "Next");
            };
            string[] names = { "繁體中文", "日本語", "English" };
            string[] codes = { "zh-TW", "ja", "en" };
            for (int i = 0; i < names.Length; i++) {
                var option = new RadioButton {
                    Text = names[i], Tag = codes[i], Checked = language == codes[i],
                    AutoSize = true, Cursor = Cursors.Hand, TabIndex = i,
                    Margin = new Padding(dp(3), dp(5), 0, dp(5))
                };
                option.CheckedChanged += delegate {
                    if (!option.Checked) return;
                    language = (string)option.Tag;
                    localize();
                };
                layout.Controls.Add(option);
            }
            buttons.TabIndex = names.Length;
            layout.Controls.Add(buttons);
            form.Controls.Add(layout);
            form.AcceptButton = next;
            form.CancelButton = cancel;
            localize();
            if (form.ShowDialog() != DialogResult.OK) return false;
        }
        // Native dialogs use the selected resources when available on Windows.
        var culture = CultureInfo.GetCultureInfo(L("zh-TW", "ja-JP", "en-US"));
        Thread.CurrentThread.CurrentUICulture = culture;
        SetThreadUILanguage((ushort)culture.LCID);
        return true;
    }
}
