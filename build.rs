use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/brand/NekoWatch.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc";
    let version = env!("CARGO_PKG_VERSION");
    let nums = version.split(['-', '+']).next().unwrap().replace('.', ",");
    fs::copy("assets/brand/NekoWatch.ico", out.join("NekoWatch.ico")).unwrap();
    for (bin, description) in [
        ("ClashNodeWatchRust", "NekoWatch Monitor"),
        ("ClashNodeWatchUI", "NekoWatch Manager"),
    ] {
        let rc = format!(
            r#"1 ICON "NekoWatch.ico"
1 VERSIONINFO
FILEVERSION {nums},0
PRODUCTVERSION {nums},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "NekoWatch\0"
      VALUE "FileDescription", "{description}\0"
      VALUE "FileVersion", "{version}\0"
      VALUE "InternalName", "{bin}\0"
      VALUE "OriginalFilename", "{bin}.exe\0"
      VALUE "ProductName", "NekoWatch\0"
      VALUE "ProductVersion", "{version}\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        );
        let file = format!("{bin}.rc");
        let resource = format!("{bin}.{}", if msvc { "res" } else { "o" });
        fs::write(out.join(&file), rc).unwrap();
        let mut cmd = if msvc {
            let mut c = Command::new("rc.exe");
            c.args(["/nologo", "/fo", &resource, &file]);
            c
        } else {
            let mut c =
                Command::new(env::var_os("WINDRES").unwrap_or_else(|| "windres.exe".into()));
            // The generated ASCII resource contains no preprocessor directives.
            let more = PathBuf::from(env::var_os("SystemRoot").unwrap())
                .join("System32")
                .join("more.com");
            c.arg(format!("--preprocessor={}", more.display()))
                .args(["-J", "rc", "-O", "coff", "-i", &file, "-o", &resource]);
            c
        };
        assert!(
            cmd.current_dir(&out)
                .status()
                .expect("Windows resource compiler (windres or rc.exe) required")
                .success()
        );
        println!(
            "cargo:rustc-link-arg-bin={bin}={}",
            out.join(resource).display()
        );
    }
}
