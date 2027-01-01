using System;
using System.IO;
using System.Reflection;
using System.Text;
using Microsoft.Win32;

// Built into AlderFlow.exe. Only the two certificate verbs run elevated.
// Both the MSIX and its public certificate are fixed build resources.
internal static partial class Setup
{
    static string InstallKey;

    [System.Runtime.InteropServices.DllImport("kernel32.dll")]
    static extern ushort GetUserDefaultUILanguage();

    static string L(string zh, string ja, string en)
    {
        switch (Environment.GetEnvironmentVariable("ALDERFLOW_SETUP_LANGUAGE")) {
            case "zh-TW": return zh;
            case "ja": return ja;
            case "en": return en;
        }
        switch (GetUserDefaultUILanguage() & 0x03ff) {
            case 0x04: return zh;
            case 0x11: return ja;
            default: return en;
        }
    }

    static string GetValue(string key, string name)
    {
        using (var k = Registry.CurrentUser.OpenSubKey(key))
            return k == null ? null : k.GetValue(name) as string;
    }

    static bool Same(string a, string b)
    {
        return String.Equals(a, b, StringComparison.OrdinalIgnoreCase);
    }

    static void Extract(string resource, string destination)
    {
        using (var data = Assembly.GetExecutingAssembly().GetManifestResourceStream("menu.msix"))
        using (var file = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
            if (data == null) throw new IOException(L("缺少內建的右鍵選單套件。",
                "内蔵のコンテキスト メニュー パッケージが見つかりません。",
                "The embedded context menu package is missing."));
            data.CopyTo(file);
        }
    }

    [STAThread]
    static int Main(string[] args)
    {
        try {
            if (args.Length == 1 && args[0] == TrustAdd) return ChangeMenuTrust(true);
            if (args.Length == 1 && args[0] == TrustRemove) return ChangeMenuTrust(false);
            if (args.Length != 2 || (args[0] != "installed" && args[0] != "development") ||
                (args[1] != "enable" && args[1] != "disable")) return 1;
            bool installed = args[0] == "installed";
            InstallKey = installed ? @"Software\AlderFlow\Install" : @"Software\AlderFlowDev\Menu";
            if (args[1] == "disable") {
                RemoveMenu();
                return 0;
            }
            if (!SupportsModernMenu()) return 10;
            InstallMenu();
            return 0;
        } catch (Exception error) {
            using (var output = new StreamWriter(Console.OpenStandardError(), new UTF8Encoding(false))) {
                output.WriteLine(error.Message);
            }
            return 1;
        }
    }
}
