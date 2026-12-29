use std::{env, fs, path::PathBuf};

// Generate a multi-resolution Windows icon at build time. No runtime assets.
fn tile(x: f64, y: f64, left: f64, top: f64, w: f64, h: f64, r: f64) -> bool {
    let a = (x - (left + w / 2.)).abs() - w / 2. + r;
    let b = (y - (top + h / 2.)).abs() - h / 2. + r;
    a.max(0.).hypot(b.max(0.)) <= r
}
fn color(x: f64, y: f64) -> [u8; 4] {
    if !tile(x, y, 2., 2., 60., 60., 14.) {
        return [0, 0, 0, 0];
    }
    let mut c = [(105. + 0.3 * y) as u8, (132. - 0.6 * y) as u8, 13, 255];
    if tile(x, y, 11., 15., 21., 18., 4.) || tile(x, y, 11., 20., 42., 29., 4.) {
        c = [154, 221, 176, 255]
    }
    if tile(x, y, 11., 26., 42., 23., 4.) {
        c = [240, 253, 250, 255]
    }
    if tile(x, y, 31., 32., 3., 11., 1.2) {
        c = [94, 120, 18, 255]
    }
    c
}
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut ico = vec![0, 0, 1, 0, 5, 0];
    let mut body = Vec::new();
    for n in [16u32, 32, 48, 64, 128] {
        let len = 40 + n * n * 4 + n.div_ceil(32) * 4 * n;
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend(len.to_le_bytes());
        ico.extend((86 + body.len() as u32).to_le_bytes());
        for a in [40, n, n * 2, 0x00200001, 0, 4 * n * n, 0, 0, 0, 0] {
            body.extend(a.to_le_bytes())
        }
        for y in (0..n).rev() {
            for x in 0..n {
                let mut sum = [0u32; 4];
                for b in 0..4 {
                    for a in 0..4 {
                        let sample = |v: u32| (v as f64 + 0.5) * 16. / n as f64;
                        let c = color(sample(4 * x + a), sample(4 * y + b));
                        for k in 0..4 {
                            sum[k] += c[k] as u32
                        }
                    }
                }
                for v in sum {
                    body.push((v / 16) as u8)
                }
            }
        }
        body.resize(body.len() + (n.div_ceil(32) * 4 * n) as usize, 0);
    }
    ico.extend(body);
    let path = out.join("alderflow.ico");
    fs::write(&path, ico).unwrap();
    build_context_menu(&out, &path);
    let rc = out.join("logo.rc");
    fs::write(
        &rc,
        format!(
            "1 ICON \"{}\"\n",
            path.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}

// Build the extension once per package version. The settings dialog and the
// installer must ship the very same signed MSIX, including its signing leaf.
fn build_context_menu(out: &std::path::Path, icon: &std::path::Path) {
    use std::process::Command;
    println!("cargo:rerun-if-changed=context-menu");
    println!("cargo:rerun-if-changed=distribution/Menu.cs");
    println!("cargo:rerun-if-changed=distribution/MenuBridge.cs");
    let source = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let menu = source.join("context-menu");
    let build_dir = out.ancestors().find(|dir| dir.file_name().is_some_and(|s| s == "build"))
        .expect("Cargo build directory");
    let manifest = fs::read_to_string(menu.join("AppxManifest.xml")).unwrap();
    let version = manifest.split("<Identity ").nth(1)
        .and_then(|v| v.split("Version=\"").nth(1))
        .and_then(|v| v.split('"').next())
        .expect("context menu version");
    let stage = build_dir.join("alderflow-shell").join(version);
    let package = stage.join(format!("AlderFlow.ContextMenu-{version}-x64.msix"));
    let public_cert = stage.join("menu.cer");
    if !package.is_file() || !public_cert.is_file() {
        let local = out.join("menu-source");
        fs::create_dir_all(&local).unwrap();
        for file in ["build.ps1", "AppxManifest.xml", "location.rs", "command.rs", "launcher.rs"] {
            fs::copy(menu.join(file), local.join(file)).unwrap();
        }
        let status = Command::new("pwsh.exe")
            .current_dir(&local)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
            .arg(local.join("build.ps1"))
            .arg("-OutDir").arg(&stage)
            .arg("-IconPath").arg(icon)
            .arg("-SignForSetup")
            .status().expect("run PowerShell 7 to build the Explorer extension");
        assert!(status.success(), "unable to build Windows 11 context menu");
    }
    let compiler = PathBuf::from(env::var_os("SystemRoot").unwrap())
        .join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
    // Framework csc cannot reliably resolve extended UNC paths from Cargo.
    for file in ["Menu.cs", "MenuBridge.cs"] {
        fs::copy(source.join("distribution").join(file), out.join(file)).unwrap();
    }
    let result = Command::new(compiler)
        .current_dir(out)
        .args(["/nologo", "/target:winexe", "/platform:x64", "/codepage:65001",
            "/optimize+", "/debug-", "/r:System.Windows.Forms.dll"])
        .args(["/out:AlderFlow.Menu.exe", "/win32icon:alderflow.ico"])
        .arg(format!("/resource:{},menu.msix", package.display()))
        .arg(format!("/resource:{},menu.cer", public_cert.display()))
        .args(["Menu.cs", "MenuBridge.cs"])
        .output().expect("compile the Explorer menu helper");
    assert!(result.status.success(), "unable to compile Explorer menu helper: {} {}",
        String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
}
