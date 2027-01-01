using System;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyCompany("AlderFlow")]
[assembly: AssemblyProduct("AlderFlow")]

internal static partial class Setup
{
    const string InstallKey = @"Software\AlderFlow\Install";
    const string RemoveKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\AlderFlow";
    const string IntegrationKey = @"Software\AlderFlow\ShellIntegration";
    const string Download = "https://aka.ms/vc14/vc_redist.x64.exe";
    const string OwnerTag = "AlderFlow.Windows.x64.1";
    const string App = @"app\AlderFlow.exe";
    const string Marker = @"app\installed.flag";
    const string Entry = "AlderFlow.exe";
    const string Remove = "Uninstall.exe";
    static readonly string Desktop = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "AlderFlow.lnk");
    static readonly string Start = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "AlderFlow.lnk");

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr LoadLibraryExW(string fileName, IntPtr hFile, uint flags);
    [DllImport("kernel32.dll")] static extern bool FreeLibrary(IntPtr h);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

    [DllImport("kernel32.dll")] static extern ushort GetUserDefaultUILanguage();

    // Match the user's Windows display language, independently of regional formats.
    static string DisplayLanguage()
    {
        switch (GetUserDefaultUILanguage() & 0x03ff) {
            case 0x04: return "zh-TW";
            case 0x11: return "ja";
            default: return "en";
        }
    }

    static string language = DisplayLanguage();

    internal static string L(string zh, string ja, string en)
    {
        return language == "zh-TW" ? zh : language == "ja" ? ja : en;
    }

    [DllImport("kernel32.dll")] static extern ushort SetThreadUILanguage(ushort languageId);

    static void ApplyDialogLanguage()
    {
        var culture = System.Globalization.CultureInfo.GetCultureInfo(L("zh-TW", "ja-JP", "en-US"));
        System.Threading.Thread.CurrentThread.CurrentUICulture = culture;
        SetThreadUILanguage((ushort)culture.LCID);
    }

    static bool Runtime()
    {
        bool first = true;
        while (true) {
            var h = LoadLibraryExW("VCRUNTIME140.dll", IntPtr.Zero, 0x800);
            if (h != IntPtr.Zero) { FreeLibrary(h); return true; }
            if (first) {
                if (MessageBox.Show(L("找不到或無法載入 VCRUNTIME140.dll。\n\n請先安裝或修復 Microsoft Visual C++ Redistributable（x64）。\n要開啟微軟官方下載連結嗎？\n\n",
                    "VCRUNTIME140.dll が見つからないか、読み込めません。\n\nMicrosoft Visual C++ 再頒布可能パッケージ (x64) をインストールまたは修復してください。\nMicrosoft 公式のダウンロードページを開きますか？\n\n",
                    "VCRUNTIME140.dll is missing or could not be loaded.\n\nInstall or repair the Microsoft Visual C++ Redistributable (x64) to continue.\nOpen the official Microsoft download link?\n\n") + Download,
                    L("AlderFlow 需要執行階段元件",
                    "AlderFlow に必要なランタイム",
                    "AlderFlow requires a runtime component"), MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return false;
                try { Process.Start(new ProcessStartInfo(Download) { UseShellExecute = true }); }
                catch { MessageBox.Show(L("請在瀏覽器開啟微軟官方連結\n",
                    "次の Microsoft 公式リンクをブラウザーで開いてください。\n",
                    "Open this Microsoft link in your browser.\n") + Download, "AlderFlow"); }
                first = false;
            }
            if (MessageBox.Show(L("請執行微軟提供的 vc_redist.x64.exe，完成安裝或修復後按「重試」。\n若需要重新開機，請按「取消」，重新開機後再啟動。\n\n",
                    "Microsoft の vc_redist.x64.exe を実行し、インストールまたは修復が完了したら「再試行」を選んでください。\n再起動が必要な場合は「キャンセル」を選び、再起動後にもう一度実行してください。\n\n",
                    "Run vc_redist.x64.exe from Microsoft. Select Retry after installation or repair finishes.\nIf Windows needs to restart, select Cancel and try again after the restart.\n\n") + Download,
                L("AlderFlow 尚未偵測到執行階段元件",
                    "必要なランタイムが見つかりません",
                    "AlderFlow could not find the runtime"), MessageBoxButtons.RetryCancel, MessageBoxIcon.Information) != DialogResult.Retry) return false;
        }
    }

    static string GetValue(string key, string name)
    {
        using (var k = Registry.CurrentUser.OpenSubKey(key)) return k == null ? null : k.GetValue(name) as string;
    }

    static bool Same(string a, string b) { return String.Equals(a, b, StringComparison.OrdinalIgnoreCase); }

    // Match current and pre-launcher owners. The engine additionally resolves
    // filesystem aliases under its integration mutex before making any edits.
    static bool MatchesIntegrationOwner(string folder, string owner)
    {
        if (folder == null || String.IsNullOrWhiteSpace(owner)) return false;
        owner = owner.Trim().Trim('"').Replace('/', '\\');
        if (owner.StartsWith(@"\\?\", StringComparison.Ordinal)) owner = owner.Substring(4);
        return Same(owner, Path.Combine(folder, Entry)) || Same(owner, Path.Combine(folder, App));
    }

    static void RemoveEmptyKey(string name)
    {
        using (var key = Registry.CurrentUser.OpenSubKey(name)) {
            if (key == null || key.ValueCount != 0 || key.SubKeyCount != 0) return;
        }
        Registry.CurrentUser.DeleteSubKey(name, false);
    }

    static bool Tagged(string folder)
    {
        string tag = Path.Combine(folder, Marker);
        return File.Exists(tag) && File.ReadAllText(tag) == OwnerTag;
    }

    static string Existing()
    {
        string path = GetValue(InstallKey, "Launcher");
        if (String.IsNullOrEmpty(path) || !Path.IsPathRooted(path) || !Same(Path.GetFileName(path), Entry)) return null;
        string dir = Path.GetDirectoryName(Path.GetFullPath(path));
        if (String.IsNullOrEmpty(dir) || !Tagged(dir)) return null;
        return dir;
    }

    static void FreeToChange(string path)
    {
        if (!File.Exists(path)) return;
        try { using (var s = File.Open(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None)) {} }
        catch (IOException) { throw new IOException(L("檔案正在使用中。請先完成檔案工作，關閉 AlderFlow，並從系統匣選「結束 AlderFlow」，再重試。\n\n",
                    "ファイルが使用中です。ファイル操作が終わったら AlderFlow を閉じ、通知領域から AlderFlow を終了して再試行してください。\n\n",
                    "The file is in use. Finish any file operations, close AlderFlow, then quit AlderFlow from the system tray and try again.\n\n") + path); }
    }

    // Only manage shortcuts that resolve to this installation.
    static void Link(string path, string target, bool create)
    {
        if (!create && !File.Exists(path)) return;
        var type = Type.GetTypeFromProgID("WScript.Shell", true);
        dynamic shell = Activator.CreateInstance(type);
        try {
            dynamic link = shell.CreateShortcut(path);
            try {
                if (File.Exists(path) && !Same((string)link.TargetPath, target)) return;
                if (!create) { File.Delete(path); return; }
                link.TargetPath = target;
                link.WorkingDirectory = Path.GetDirectoryName(target);
                link.IconLocation = target + ",0";
                link.Description = "AlderFlow";
                link.Save();
            } finally { Marshal.FinalReleaseComObject(link); }
        } finally { Marshal.FinalReleaseComObject(shell); }
    }

    static void RemoveEmpty(string dir)
    {
        if (!Directory.Exists(dir)) return;
        try { Directory.Delete(dir, false); } catch (IOException) { }
    }

    [STAThread]
    static int Main(string[] args)
    {
        SetProcessDPIAware();
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        try {
#if UNINSTALL
            if (args.Length == 1 && args[0] == TrustRemove) return ChangeMenuTrust(false);
            LoadInstalledLanguage();
            ApplyDialogLanguage();
            return Uninstall(args);
#else
            if (args.Length == 1 && args[0] == TrustAdd) return ChangeMenuTrust(true);
            if (args.Length == 1 && args[0] == TrustRemove) return ChangeMenuTrust(false);
            if (!ChooseLanguage()) return 2;
            return Install();
#endif
        } catch (Exception ex) {
            MessageBox.Show(ex.Message, L("AlderFlow 無法完成操作",
                    "AlderFlow で操作を完了できませんでした",
                    "AlderFlow could not finish the operation"), MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }

#if !UNINSTALL
    static void Extract(string resource, string destination)
    {
        using (var bytes = Assembly.GetExecutingAssembly().GetManifestResourceStream(resource))
        using (var output = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
            if (bytes == null) throw new IOException(L("安裝檔缺少元件，請重新取得完整安裝檔。",
                    "必要なファイルが含まれていません。インストーラーをもう一度ダウンロードしてください。",
                    "A component is missing. Download the complete installer again."));
            using (var stream = new GZipStream(bytes, CompressionMode.Decompress)) stream.CopyTo(output);
        }
    }

    static string Destination(string path, string previous)
    {
        if (String.IsNullOrWhiteSpace(path) || path.Length < 3 || path[1] != ':' || path[2] != '\\')
            throw new IOException(L("請選擇本機磁碟上的完整安裝路徑。",
                    "ローカルドライブ上のインストール先をフルパスで指定してください。",
                    "Enter the full path to a folder on a local drive."));
        string folder = Path.GetFullPath(path).TrimEnd('\\');
        if (folder.Length <= 3 || folder.Length > 210 || folder.Contains("\"") ||
            (previous != null && !Same(folder, previous))) throw new IOException(L("請選擇可寫入的安裝資料夾，路徑長度請控制在 210 個字元以內。",
                    "書き込み可能なフォルダーを選び、パスを 210 文字以内にしてください。",
                    "Choose a writable folder with a path of 210 characters or fewer."));
        if (previous == null && Directory.Exists(folder) && Directory.GetFileSystemEntries(folder).Length != 0)
            throw new IOException(L("安裝位置已有其他檔案，請指定空白資料夾或新的子資料夾。\n\n",
                    "このフォルダーにはファイルがあります。空のフォルダーか新しいサブフォルダーを選んでください。\n\n",
                    "This folder already contains files. Choose an empty folder or a new subfolder.\n\n") + folder);
        if (File.Exists(Path.Combine(folder, @"app\portable.flag")))
            throw new IOException(L("這裡已有攜帶版，請選擇其他安裝位置。",
                    "ポータブル版があるため、別のインストール先を選んでください。",
                    "This folder contains a portable copy. Choose a different location."));
        foreach (var pathPart in new string[] { folder, Path.Combine(folder,"app") }) {
            if (Directory.Exists(pathPart) && (File.GetAttributes(pathPart) & FileAttributes.ReparsePoint) != 0)
                throw new IOException(L("請使用實際資料夾作為安裝位置。",
                    "リンク先ではなく、実際のフォルダーを選んでください。",
                    "Choose a folder that is not a symbolic link or junction."));
        }
        return folder;
    }

    // Record just the values touched by this deployment, including their
    // original registry types. Never roll back a different writer's changes.
    sealed class Registration
    {
        readonly System.Collections.Generic.Stack<Action> undo = new System.Collections.Generic.Stack<Action>();

        RegistryKey Open(string path)
        {
            RegistryKey key = Registry.CurrentUser.OpenSubKey(path, true);
            if (key != null) return key;
            key = Registry.CurrentUser.CreateSubKey(path);
            undo.Push(delegate { RemoveEmptyKey(path); });
            return key;
        }

        void Write(RegistryKey key, string path, string name, object next, RegistryValueKind kind)
        {
            object old = key.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
            RegistryValueKind oldKind = old == null ? RegistryValueKind.Unknown : key.GetValueKind(name);
            if (oldKind == kind && Object.Equals(old, next)) return;
            undo.Push(delegate {
                using (var current = Registry.CurrentUser.OpenSubKey(path, true)) {
                    if (current == null ||
                        !Object.Equals(current.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames), next) ||
                        current.GetValueKind(name) != kind) return;
                    if (old == null) current.DeleteValue(name, false);
                    else current.SetValue(name, old, oldKind);
                }
            });
            key.SetValue(name, next, kind);
        }

        internal void Register(string folder)
        {
            string target = Path.Combine(folder, Entry);
            using (var key = Open(RemoveKey)) {
                var version = (AssemblyInformationalVersionAttribute)Attribute.GetCustomAttribute(
                    Assembly.GetExecutingAssembly(), typeof(AssemblyInformationalVersionAttribute));
                Write(key, RemoveKey, "DisplayName", "AlderFlow", RegistryValueKind.String);
                Write(key, RemoveKey, "DisplayVersion", version.InformationalVersion, RegistryValueKind.String);
                Write(key, RemoveKey, "Publisher", "AlderFlow", RegistryValueKind.String);
                Write(key, RemoveKey, "DisplayIcon", "\"" + target + "\",0", RegistryValueKind.String);
                Write(key, RemoveKey, "InstallLocation", folder, RegistryValueKind.String);
                Write(key, RemoveKey, "UninstallString", "\"" + Path.Combine(folder, Remove) + "\"", RegistryValueKind.String);
                Write(key, RemoveKey, "NoModify", 1, RegistryValueKind.DWord);
                Write(key, RemoveKey, "NoRepair", 1, RegistryValueKind.DWord);
            }
            using (var key = Open(InstallKey)) Write(key, InstallKey, "Launcher", target, RegistryValueKind.String);
        }

        internal void Rollback()
        {
            Exception first = null;
            while (undo.Count > 0) {
                try { undo.Pop()(); }
                catch (Exception ex) { if (first == null) first = ex; }
            }
            if (first != null) throw new IOException(L("部分安裝登錄資訊無法還原。請重新執行安裝程式。",
                "インストール情報の一部を復元できませんでした。セットアップを再実行してください。",
                "Some installation details could not be restored. Run setup again.") + "\n\n" + first.Message, first);
        }
    }

    static void Deploy(string folder, bool existing, string options)
    {
        string[] files = { App, Entry, Remove, Marker };
        foreach (string file in files) FreeToChange(Path.Combine(folder, file));
        bool newFolder = !Directory.Exists(folder);
        string temp = Path.Combine(folder, "install-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(temp);
        int count = 0;
        bool installed = false;
        var registration = new Registration();
        try {
            Extract("core.gz", Path.Combine(temp, "0"));
            Extract("entry.gz", Path.Combine(temp, "1"));
            Extract("remove.gz", Path.Combine(temp, "2"));
            File.WriteAllText(Path.Combine(temp, "3"), OwnerTag);
            Directory.CreateDirectory(Path.Combine(folder, "app"));
            for (int i = 0; i < files.Length; ++i) {
                string path = Path.Combine(folder, files[i]);
                if (existing && File.Exists(path)) File.Move(path, Path.Combine(temp, "old" + i));
                count = i + 1;
                File.Move(Path.Combine(temp, i.ToString()), path);
            }
            registration.Register(folder);
            // A fresh independent install has no integration work. An update
            // must still undo this installation's previous settings.
            if (existing || options != Wizard.Independent || GetValue(IntegrationKey, "Owner") != null)
                ApplyIntegration(folder, options);
            installed = true;
        } catch {
            try {
                for (int i = count - 1; i >= 0; --i) {
                    string path = Path.Combine(folder, files[i]);
                    string old = Path.Combine(temp, "old" + i);
                    if (!File.Exists(Path.Combine(temp, i.ToString()))) File.Delete(path);
                    if (File.Exists(old)) File.Move(old, path);
                }
            } finally {
                registration.Rollback();
            }
            throw;
        } finally {
            for (int i = 0; i < files.Length; ++i) {
                File.Delete(Path.Combine(temp, i.ToString()));
                if (installed)
                    File.Delete(Path.Combine(temp, "old" + i));
            }
            RemoveEmpty(temp);
            if (!installed && !existing) {
                RemoveEmpty(Path.Combine(folder, "app"));
                if (newFolder) RemoveEmpty(folder);
            }
        }
    }

    static string InitialOptions(string previous)
    {
        if (!MatchesIntegrationOwner(previous, GetValue(IntegrationKey, "Owner")))
            return Wizard.Independent;
        string json = GetValue(IntegrationKey, "Options");
        if (String.IsNullOrEmpty(json)) return Wizard.Independent;
        var serializer = new System.Web.Script.Serialization.JavaScriptSerializer();
        var opts = serializer.Deserialize<System.Collections.Generic.Dictionary<string, object>>(json);
        object value;
        string result = "0";
        foreach (string key in new [] { "folders", "drives", "context", "hotkey", "startup", "redirect", "select" }) {
            bool enabled = opts.TryGetValue(key, out value) ? Convert.ToBoolean(value) : key == "select";
            result += enabled ? "1" : "0";
        }
        return result;
    }

    sealed class IntegrationError : IOException
    {
        internal IntegrationError(string message) : base(message) {}
    }

    static void ApplyIntegration(string folder, string options)
    {
        // Use the installed engine's normal integration journal and ownership checks.
        // The outer launcher deliberately does not wait for ordinary navigation.
        var info = new ProcessStartInfo(Path.Combine(folder, App), "--setup-apply " + options) {
            WorkingDirectory = folder, UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardError = true, StandardErrorEncoding = Encoding.UTF8
        };
        info.EnvironmentVariables["ALDERFLOW_SETUP_LANGUAGE"] = language;
        using (var process = Process.Start(info)) {
            string message = process.StandardError.ReadToEnd().Trim();
            process.WaitForExit();
            if (process.ExitCode != 0) {
                if (message.Length == 0) message = L("主程式結束代碼 ",
                    "AlderFlow の終了コード ",
                    "AlderFlow exited with code ") + process.ExitCode;
                string hint = options == Wizard.Independent ? "" :
                    L("\n\n若要保留原有整合並繼續安裝，請選「獨立使用」。",
                    "\n\n既存の連携設定を維持してインストールを続けるには、最初のモードを選んでください。",
                    "\n\nChoose the first mode to keep existing integration settings and continue installing.");
                throw new IntegrationError(L("無法套用 Windows 整合。\n\n",
                    "Windows 連携を適用できませんでした。\n\n",
                    "Could not apply Windows integration settings.\n\n") + message + hint);
            }
        }
    }

    // Both Session and Preferences supply defaults for omitted fields.
    // Never replace a profile, including one created concurrently by the app.
    static void InitializeProfileLanguage()
    {
        string dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "AlderFlow");
        string profile = Path.Combine(dir, "session.json");
        if (File.Exists(profile)) return;
        Directory.CreateDirectory(dir);
        string temp = Path.Combine(dir, "session." + Guid.NewGuid().ToString("N") + ".tmp");
        try {
            File.WriteAllText(temp, "{\"prefs\":{\"language\":\"" + language + "\"}}", new UTF8Encoding(false));
            File.Move(temp, profile);
        } catch (IOException) {
            if (!File.Exists(profile)) throw;
        } finally {
            File.Delete(temp);
        }
    }

    static int Install()
    {
        if (!Runtime()) return 2;
        string previous = Existing();
        string def = previous ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "AlderFlow");
        using (var wizard = new Wizard(def, previous != null, InitialOptions(previous),
            previous == null || File.Exists(Desktop), previous == null || File.Exists(Start))) {
            string folder;
            while (true) {
                if (wizard.ShowDialog() != DialogResult.OK) return 2;
                try {
                    folder = Destination(wizard.Destination, previous);
                    Deploy(folder, previous != null, wizard.IntegrationCode);
                    break;
                } catch (Exception ex) {
                    MessageBox.Show(ex.Message, L("無法完成安裝",
                    "インストールを完了できませんでした",
                    "Installation could not be completed"), MessageBoxButtons.OK, MessageBoxIcon.Warning);
                    wizard.ReturnAfterError(ex is IntegrationError);
                }
            }
            try {
                InitializeProfileLanguage();
            } catch (Exception ex) {
                MessageBox.Show(L("已完成安裝，但無法儲存首次啟動的語言。可在 AlderFlow 的「設定」中變更語言。",
                    "インストールは完了しましたが、初回起動時の言語を保存できませんでした。AlderFlow の設定で言語を変更できます。",
                    "Installation finished, but the initial language could not be saved. You can change it in AlderFlow Settings.") +
                    "\n\n" + ex.Message, "AlderFlow", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            }
            bool menuReady = ConfigureMenu(wizard.IntegrationCode[3] == '1');
            string target = Path.Combine(folder, Entry);
            try {
                Link(Start, target, wizard.StartLink);
                Link(Desktop, target, wizard.DesktopLink);
            } catch (Exception ex) {
                MessageBox.Show(L("已完成安裝，但無法調整捷徑。\n",
                    "インストールは完了しましたが、ショートカットを変更できませんでした。\n",
                    "Installation finished, but the shortcuts could not be updated.\n") + ex.Message + "\n\n" + target, "AlderFlow");
            }
            bool background = wizard.IntegrationCode[4] == '1' || wizard.IntegrationCode[6] == '1';
            if (wizard.Launch || background) {
                Process.Start(new ProcessStartInfo(target, wizard.Launch ? "" : "--background")
                    { UseShellExecute = false, WorkingDirectory = folder });
            }
            if (!wizard.Launch && menuReady) {
                string status = background ? L("已在系統匣啟動，以便使用背景功能。",
                    "バックグラウンド機能を使えるように、通知領域で起動しました。",
                    "AlderFlow is running in the system tray for background features.") : L("下次開啟後即可使用這些設定。",
                    "次回の起動時から設定が反映されます。",
                    "Your settings will take effect the next time you open AlderFlow.");
                MessageBox.Show(L("AlderFlow 已安裝完成。\n",
                    "AlderFlow のインストールが完了しました。\n",
                    "AlderFlow is installed.\n") + folder + "\n\n" + status +
                    L("\n你可以在「設定」的「Windows 整合」調整或還原設定。",
                    "\n「設定」の「Windows 連携」で設定を変更したり、元に戻したりできます。",
                    "\nTo change or restore these options, open Windows integration in Settings."), "AlderFlow", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }
        return 0;
    }
#endif
}
