using System;
using System.ComponentModel;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography.X509Certificates;
using System.Security.Principal;
using System.Text;
using System.Windows.Forms;
using Microsoft.Win32;

internal static partial class Setup
{
    // Keep the original package family so a pre-rename menu can be upgraded.
    const string MenuQuery = " -Name 'AlderFiles.ContextMenu' | Where-Object { $_.Publisher -eq 'CN=AlderFiles Local Context Menu' } ";
    const string ManagedMenu = "MenuPackage";
    const string ManagedTrust = "MenuCertificate";
    const string PreviousTrust = "PreviousMenuCertificates";
    const string TrustAdd = "--add-menu-certificate";
    const string TrustRemove = "--remove-menu-certificate";

    [DllImport("shell32.dll")]
    static extern void SHChangeNotify(int change, uint flags, IntPtr first, IntPtr second);

    // Use the system's Windows PowerShell Appx module. Commands are fixed.
    // Paths and package identifiers are data and never appear in script text.
    static string Appx(string action, string file, string package)
    {
        string home = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0");
        string script = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; " +
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); try { " +
            "Import-Module (Join-Path $PSHOME 'Modules\\Appx\\Appx.psd1'); " +
            action + " } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }";
        var info = new ProcessStartInfo(Path.Combine(home, "powershell.exe"),
            "-NoLogo -NoProfile -NonInteractive -Command \"" + script + "\"") {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Environment.SystemDirectory,
            RedirectStandardOutput = true, RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
        };
        info.EnvironmentVariables["PSModulePath"] = Path.Combine(home, "Modules");
        info.EnvironmentVariables["ALDER_MENU_FILE"] = file ?? "";
        info.EnvironmentVariables["ALDER_MENU_ID"] = package ?? "";
        using (var process = Process.Start(info)) {
            var errors = process.StandardError.ReadToEndAsync();
            string result = process.StandardOutput.ReadToEnd().Trim();
            process.WaitForExit();
            string message = errors.Result.Trim();
            if (process.ExitCode != 0 && message == "Windows 無法重新註冊右鍵選單。")
                throw new IOException(L(message, "コンテキスト メニューを再登録できませんでした。",
                    "Windows could not register the context menu again."));
            if (process.ExitCode != 0)
                throw new IOException(message.Length == 0
                    ? L("Windows 無法處理右鍵套件，代碼 ", "Windows でコンテキスト メニューのパッケージを処理できませんでした。終了コード ", "Windows could not process the context menu package. Exit code ") + process.ExitCode
                    : message);
            return result;
        }
    }

    static X509Certificate2 MenuCertificate()
    {
        using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("menu.cer"))
        using (var data = new MemoryStream()) {
            if (stream == null) throw new IOException(L("安裝檔缺少右鍵套件的公開憑證。",
                "インストーラーにコンテキスト メニューのパッケージの公開証明書がありません。",
                "The installer is missing the public certificate for the context menu package."));
            stream.CopyTo(data);
            return new X509Certificate2(data.ToArray());
        }
    }

    static bool Trusted(X509Store store, X509Certificate2 cert)
    {
        return store.Certificates.Find(X509FindType.FindByThumbprint, cert.Thumbprint, false).Count != 0;
    }

    // Only this build's embedded public certificate can be added or removed.
    // Never take a certificate path, thumbprint, package or script from argv.
    static int ChangeMenuTrust(bool add)
    {
        if (!new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator)) return 1;
        using (var cert = MenuCertificate())
        using (var store = new X509Store(StoreName.TrustedPeople, StoreLocation.LocalMachine)) {
            store.Open(OpenFlags.ReadWrite | OpenFlags.OpenExistingOnly);
            if (add) {
                if (Trusted(store, cert)) return 2;
                store.Add(cert);
            } else if (Trusted(store, cert)) {
                // A second Windows account may still need this certificate.
                string others = Appx("Get-AppxPackage -AllUsers" + MenuQuery +
                    "| Select-Object -ExpandProperty PackageFullName", null, null);
                if (others.Length != 0) return 2;
                store.Remove(cert);
            }
        }
        return 0;
    }

    static bool ElevateMenuTrust(bool add)
    {
        try {
            using (var p = Process.Start(new ProcessStartInfo(Application.ExecutablePath, add ? TrustAdd : TrustRemove) {
                UseShellExecute = true, Verb = "runas", WorkingDirectory = Environment.SystemDirectory
            })) {
                p.WaitForExit();
                if (p.ExitCode == 2) return false;
                if (p.ExitCode != 0) throw new IOException(L("Windows 無法調整右鍵套件的專用憑證。",
                    "コンテキスト メニューのパッケージ専用の証明書を変更できませんでした。",
                    "Windows could not change the certificate for the context menu package."));
                return true;
            }
        } catch (Win32Exception ex) {
            if (ex.NativeErrorCode == 1223) throw new IOException(L("未核准管理員權限，右鍵套件的憑證未變更。",
                "管理者権限が許可されなかったため、コンテキスト メニューの証明書は変更されませんでした。",
                "Administrator permission was denied. The context menu certificate was left unchanged."));
            throw;
        }
    }

    // HKCU records describe ownership only. The elevated process accepts no
    // caller-supplied certificate, path or thumbprint, even after a key change.
    static List<string> ManagedCertificates(RegistryKey key)
    {
        var records = new List<string>();
        string current = key.GetValue(ManagedTrust) as string;
        if (!String.IsNullOrEmpty(current)) records.Add(current);
        string[] previous = key.GetValue(PreviousTrust) as string[];
        if (previous != null) {
            foreach (string thumb in previous)
                if (!String.IsNullOrEmpty(thumb) && !records.Exists(value => Same(value, thumb)))
                    records.Add(thumb);
        }
        return records;
    }

    static bool HasManagedTrust()
    {
        using (var key = Registry.CurrentUser.OpenSubKey(InstallKey))
            return key != null && ManagedCertificates(key).Count != 0;
    }

    static void RetainCertificate(RegistryKey key, string thumb)
    {
        var previous = ManagedCertificates(key);
        previous.RemoveAll(value => Same(value, thumb));
        // Persist the old owner before replacing the legacy single-value record.
        if (previous.Count != 0) key.SetValue(PreviousTrust, previous.ToArray(), RegistryValueKind.MultiString);
        key.SetValue(ManagedTrust, thumb, RegistryValueKind.String);
        if (previous.Count == 0) key.DeleteValue(PreviousTrust, false);
    }

    static void RemoveMenu()
    {
        // Both profiles use one package registration per Windows user.
        // Do not unregister it while the other profile has an active command.
        string other = Same(InstallKey, @"Software\AlderFlow\Install")
            ? @"Software\AlderFlowDev\ShellIntegration" : @"Software\AlderFlow\ShellIntegration";
        if (!String.IsNullOrWhiteSpace(GetValue(other, "Owner")) &&
            System.Text.RegularExpressions.Regex.IsMatch(GetValue(other, "Options") ?? "", @"""context""\s*:\s*true\b"))
            return;
        using (var key = Registry.CurrentUser.OpenSubKey(InstallKey, true)) {
            if (key == null) return;
            string managed = key.GetValue(ManagedMenu) as string;
            if (!String.IsNullOrEmpty(managed)) {
                Appx("Get-AppxPackage" + MenuQuery +
                    "| Where-Object { $_.PackageFullName -eq $env:ALDER_MENU_ID } " +
                    "| ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName -ErrorAction Stop }", null, managed);
                key.DeleteValue(ManagedMenu, false);
                SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero);
            }
            var records = ManagedCertificates(key);
            if (records.Count == 0) return;
            using (var cert = MenuCertificate()) {
                if (!records.Exists(value => Same(value, cert.Thumbprint))) return;
                using (var store = new X509Store(StoreName.TrustedPeople, StoreLocation.LocalMachine)) {
                    store.Open(OpenFlags.ReadOnly);
                    if (Trusted(store, cert) && !ElevateMenuTrust(false)) return;
                }
                // Only the matching, now absent leaf can be forgotten. Keep a
                // shared certificate or a previous build's leaf for its owner.
                records.RemoveAll(value => Same(value, cert.Thumbprint));
                if (records.Count == 0) {
                    key.DeleteValue(ManagedTrust, false);
                    key.DeleteValue(PreviousTrust, false);
                } else {
                    key.SetValue(ManagedTrust, records[0], RegistryValueKind.String);
                    records.RemoveAt(0);
                    if (records.Count == 0) key.DeleteValue(PreviousTrust, false);
                    else key.SetValue(PreviousTrust, records.ToArray(), RegistryValueKind.MultiString);
                }
            }
        }
    }

#if !UNINSTALL
    static bool SupportsModernMenu()
    {
        int build;
        string osBuild = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber", "") as string;
        if (!Int32.TryParse(osBuild, out build)) throw new IOException(L("無法辨識 Windows 組建版本。",
            "Windows のビルド番号を取得できませんでした。", "Could not determine the Windows build number."));
        return build >= 22000;
    }

    static void InstallMenu()
    {
        if (!SupportsModernMenu()) return;
        const string current = "Get-AppxPackage" + MenuQuery +
            "| Where-Object { [version]$_.Version -ge [version]'1.0.7.0' } | Select-Object -First 1";
        const string query = current + " | Where-Object { $_.Status -eq 'Ok' } | Select-Object -ExpandProperty PackageFullName";
        // Applying an already enabled switch is also a repair. Repair a registered
        // build in place, so we never downgrade it or trust another build's cert.
        string registered = Appx("$p = " + current + "; if ($p) { " +
            "$manifest = Join-Path $p.InstallLocation 'AppxManifest.xml'; " +
            "Add-AppxPackage -Path $manifest -Register -DisableDevelopmentMode -ErrorAction Stop; " +
            "$id = " + query + "; if (!$id) { throw 'Windows 無法重新註冊右鍵選單。' }; $id }", null, null);
        if (registered.Length != 0) {
            SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero);
            return;
        }
        string file = Path.Combine(Path.GetTempPath(), "AlderFlow-Menu-" + Guid.NewGuid().ToString("N") + ".msix");
        try {
            Extract("menu.gz", file);
            using (var key = Registry.CurrentUser.CreateSubKey(InstallKey))
            using (var cert = MenuCertificate())
            using (var store = new X509Store(StoreName.TrustedPeople, StoreLocation.LocalMachine)) {
                store.Open(OpenFlags.ReadOnly);
                if (!Trusted(store, cert) && ElevateMenuTrust(true))
                    RetainCertificate(key, cert.Thumbprint);
                string name = Appx("Add-AppxPackage -Path $env:ALDER_MENU_FILE -ErrorAction Stop; " + query, file, null);
                if (name.Length == 0) throw new IOException(L("Windows 未完成這個帳號的右鍵選單註冊。",
                    "このアカウントにコンテキスト メニューを登録できませんでした。",
                    "Windows could not register the context menu for this account."));
                key.SetValue(ManagedMenu, name);
            }
            SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero);
        } finally { File.Delete(file); }
    }

    static bool ConfigureMenu(bool enabled)
    {
        while (true) {
            try {
                if (enabled) InstallMenu(); else RemoveMenu();
                return true;
            } catch (Exception ex) {
                string message = enabled
                    ? L("AlderFlow 已安裝，但 Windows 11 第一層選單尚未啟用。按「重試」重新註冊，或按「取消」保留傳統右鍵選單。",
                        "AlderFlow はインストールされましたが、Windows 11 の右クリック メニューの最上位に表示されません。［再試行］で登録し直すか、［キャンセル］で従来のメニューを使用してください。",
                        "AlderFlow is installed, but its command is missing from the main Windows 11 context menu. Choose Retry to register it again or Cancel to keep using the classic menu.")
                    : L("AlderFlow 已安裝，但前次安裝的右鍵擴充套件尚未完整移除。",
                        "AlderFlow はインストールされましたが、以前のコンテキスト メニュー拡張機能を完全に削除できませんでした。",
                        "AlderFlow is installed, but the previous context menu extension could not be fully removed.");
                if (MessageBox.Show(message + "\n\n" + ex.Message, L("Windows 11 右鍵選單", "Windows 11 のコンテキスト メニュー", "Windows 11 context menu"),
                    MessageBoxButtons.RetryCancel, MessageBoxIcon.Warning) != DialogResult.Retry) return false;
            }
        }
    }
#endif
}
