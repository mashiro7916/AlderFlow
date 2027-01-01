using System;
using System.ComponentModel;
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
            if (process.ExitCode != 0)
                throw new IOException(message.Length == 0 ? "Windows 無法處理右鍵套件，代碼 " + process.ExitCode : message);
            return result;
        }
    }

    static X509Certificate2 MenuCertificate()
    {
        using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("menu.cer"))
        using (var data = new MemoryStream()) {
            if (stream == null) throw new IOException("安裝檔缺少右鍵套件的公開憑證。");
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
                    "| Where-Object { [version]$_.Version -eq [version]'1.0.6.0' } | Select-Object -ExpandProperty PackageFullName", null, null);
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
                if (p.ExitCode != 0) throw new IOException("Windows 無法調整右鍵套件的專用憑證。");
                return true;
            }
        } catch (Win32Exception ex) {
            if (ex.NativeErrorCode == 1223) throw new IOException("未核准管理員權限，右鍵套件的憑證未變更。");
            throw;
        }
    }

    static void RemoveMenu()
    {
        string managed = GetValue(InstallKey, ManagedMenu);
        string thumb = GetValue(InstallKey, ManagedTrust);
        if (String.IsNullOrEmpty(managed) && String.IsNullOrEmpty(thumb)) return;
        using (var key = Registry.CurrentUser.OpenSubKey(InstallKey, true)) {
            if (key == null) return;
            if (!String.IsNullOrEmpty(managed)) {
                Appx("Get-AppxPackage" + MenuQuery +
                    "| Where-Object { $_.PackageFullName -eq $env:ALDER_MENU_ID } " +
                    "| ForEach-Object { Remove-AppxPackage -Package $_.PackageFullName -ErrorAction Stop }", null, managed);
                key.DeleteValue(ManagedMenu, false);
                SHChangeNotify(0x08000000, 0, IntPtr.Zero, IntPtr.Zero);
            }
            if (!String.IsNullOrEmpty(thumb)) {
                using (var cert = MenuCertificate())
                using (var store = new X509Store(StoreName.TrustedPeople, StoreLocation.LocalMachine)) {
                    store.Open(OpenFlags.ReadOnly);
                    if (Same(thumb, cert.Thumbprint) && Trusted(store, cert)) ElevateMenuTrust(false);
                }
                key.DeleteValue(ManagedTrust, false);
            }
        }
    }

#if !UNINSTALL
    static bool SupportsModernMenu()
    {
        int build;
        string osBuild = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber", "") as string;
        if (!Int32.TryParse(osBuild, out build)) throw new IOException("無法辨識 Windows 組建版本。");
        return build >= 22000;
    }

    static void InstallMenu()
    {
        if (!SupportsModernMenu()) return;
        const string current = "Get-AppxPackage" + MenuQuery +
            "| Where-Object { [version]$_.Version -ge [version]'1.0.6.0' } | Select-Object -First 1";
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
                    key.SetValue(ManagedTrust, cert.Thumbprint);
                string name = Appx("Add-AppxPackage -Path $env:ALDER_MENU_FILE -ErrorAction Stop; " + query, file, null);
                if (name.Length == 0) throw new IOException("Windows 未完成這個帳號的右鍵選單註冊。");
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
                    ? "AlderFlow 已安裝，但 Windows 11 第一層選單尚未啟用。按「重試」重新註冊，或按「取消」保留傳統右鍵選單。"
                    : "AlderFlow 已安裝，但前次安裝的右鍵擴充套件尚未完整移除。";
                if (MessageBox.Show(message + "\n\n" + ex.Message, "Windows 11 右鍵選單",
                    MessageBoxButtons.RetryCancel, MessageBoxIcon.Warning) != DialogResult.Retry) return false;
            }
        }
    }
#endif
}
