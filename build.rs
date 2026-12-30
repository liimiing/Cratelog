fn main() {
    println!("cargo:rerun-if-changed=assets/cratelog.ico");
    println!("cargo:rerun-if-changed=assets/brand.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let rc=std::process::Command::new("powershell.exe").args(["-NoProfile","-Command","(Get-ChildItem 'C:\\Program Files (x86)\\Windows Kits\\10\\bin\\*\\x64\\rc.exe' | Sort-Object FullName | Select-Object -Last 1).FullName"]).output().unwrap();
    let res = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("brand.res");
    let code = std::process::Command::new(String::from_utf8(rc.stdout).unwrap().trim())
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("assets/brand.rc")
        .status()
        .unwrap();
    assert!(code.success());
    println!("cargo:rustc-link-arg={}", res.display());
}
