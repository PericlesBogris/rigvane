/// Embed RigvaneSensor.exe when RIGVANE_SENSOR_BIN points at it (build.ps1
/// sets it); otherwise embed nothing and the app says the sensor is missing.
fn embed_sensor() {
    println!("cargo:rerun-if-env-changed=RIGVANE_SENSOR_BIN");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("sensor.bin");
    let bytes = match std::env::var("RIGVANE_SENSOR_BIN") {
        Ok(p) if !p.trim().is_empty() => {
            println!("cargo:rerun-if-changed={p}");
            std::fs::read(&p).unwrap_or_else(|e| panic!("RIGVANE_SENSOR_BIN {p}: {e}"))
        }
        _ => Vec::new(),
    };
    std::fs::write(out, bytes).unwrap();
}

fn main() {
    embed_sensor();
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/volume.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // the speaker second: the "Rigvane volume" shortcut uses icon index 1
        res.set_icon("assets/icon.ico")
            .set_icon_with_id("assets/volume.ico", "2")
            .set("ProductName", "Rigvane")
            .set("FileDescription", "Rigvane system monitor")
            .set("CompanyName", "Hydra Web");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon resource not embedded: {e}");
        }
    }
}
