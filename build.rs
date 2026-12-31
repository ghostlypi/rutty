//! Compiles the WGSL shaders to SPIR-V at build time, so no shader toolchain is needed.
use naga::{back::spv, front::wgsl, valid};

fn main() {
    compile("shader");
    compile("image");
}

fn compile(name: &str) {
    println!("cargo:rerun-if-changed=src/{name}.wgsl");
    let src = std::fs::read_to_string(format!("src/{name}.wgsl")).unwrap();
    let module = wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::IMMEDIATES)
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
    let mut opts = spv::Options { lang_version: (1, 3), ..Default::default() };
    // naga flips Y for WebGPU conventions; we use Vulkan's own.
    opts.flags.remove(spv::WriterFlags::ADJUST_COORDINATE_SPACE | spv::WriterFlags::DEBUG);
    let words = spv::write_vec(&module, &info, &opts, None).unwrap();
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join(format!("{name}.spv"));
    std::fs::write(out, bytes).unwrap();
}
